UNSET = Object.new.freeze

# Converts between Ruby values and their wire representation.
module Codec
  module_function

  def immutable(value)
    case value
    when String then value.dup.freeze
    when Array then value.map { |item| immutable(item) }.freeze
    when Hash
      value.to_h { |key, item| [immutable(key), immutable(item)] }.freeze
    when Proc then value.freeze
    else value
    end
  end

  def decode(value, schema)
    convert(value, schema, mode: :decode)
  end

  def encode(value, schema = :unknown, mode: :encode)
    convert(value, schema, mode: mode)
  end

  def convert(value, schema, mode:)
    outgoing = mode != :decode
    schema = resolve(schema)
    if schema.is_a?(Class) && schema <= Record
      return outgoing ? schema.__encode(value, mode: mode) : schema.from_h(value)
    end

    kind, *args = schema
    case kind
    when :unknown
      outgoing ? wire_value(value, mode: mode) : immutable(value)
    when :enum
      # Enum constants describe known values. The wire value can be newer.
      immutable(value)
    when :union
      convert(value, best_match(value, args, outgoing: outgoing), mode: mode)
    when :tagged
      tag, cases, default = args
      convert(value, cases.fetch(tag_value(value, tag), default), mode: mode)
    when :intersection
      intersection(value, args, mode: mode)
    when :array
      expect(value.is_a?(Array), outgoing, "an array")
      value.map { |item| convert(item, args[0], mode: mode) }.freeze
    when :map
      expect(value.is_a?(Hash), outgoing, "an object")
      value.to_h { |key, item| [immutable(key), convert(item, args[0], mode: mode)] }.freeze
    when :bytes
      expect(value.is_a?(String), outgoing, "a byte string")
      outgoing ? [value].pack("m0") : value.unpack1("m0").b.freeze
    when :binary
      expect(value.is_a?(String) || (outgoing && value.is_a?(FileUpload)), outgoing, "binary data")
      value.is_a?(String) ? value.b.freeze : value
    else
      expect(primitive?(value, kind), outgoing, kind.to_s)
      immutable(value)
    end
  rescue ArgumentError
    raise if outgoing

    raise DecodeError, "Invalid response data", cause: nil
  end

  def resolve(schema)
    while schema.is_a?(Proc)
      schema = schema.call
      return schema if schema.is_a?(Class) && schema <= Record

      schema = schema::SCHEMA
    end
    schema
  end

  def primitive?(value, kind)
    case kind
    when :string, :bytes, :binary then value.is_a?(String)
    when :integer then value.is_a?(Integer)
    when :number then value.is_a?(Numeric)
    when :boolean then value.equal?(true) || value.equal?(false)
    when :null then value.nil?
    end
  end

  def expect(condition, outgoing, expected)
    return if condition

    raise(outgoing ? ArgumentError : DecodeError, "Expected #{expected}")
  end

  def wire_value(value, mode:)
    case value
    when Record then value.class.__encode(value, mode: mode)
    when Hash then value.transform_values { |item| wire_value(item, mode: mode) }
    when Array then value.map { |item| wire_value(item, mode: mode) }
    else value
    end
  end

  def best_match(value, schemas, outgoing:)
    scores = schemas.map { |schema| score(value, schema, outgoing: outgoing) }
    index = scores.each_index.select { |i| scores[i] }.max_by { |i| scores[i] }
    index ? schemas[index] : :unknown
  end

  def score(value, schema, outgoing:)
    schema = resolve(schema)
    return schema.__score(value, outgoing: outgoing) if schema.is_a?(Class) && schema <= Record

    kind, *args = schema
    case kind
    when :unknown then 0
    when :enum
      return 4 if args[0].include?(value)

      1 if args[0].any? { |item| item.class == value.class }
    when :union
      args.filter_map { |member| score(value, member, outgoing: outgoing) }.max
    when :intersection
      matches = args.map { |member| score(value, member, outgoing: outgoing) }
      matches.max if matches.all?
    when :tagged
      return 5 if args[1].key?(tag_value(value, args[0]))

      score(value, args[2], outgoing: outgoing)
    when :array then score_items(value, args[0], outgoing: outgoing) if value.is_a?(Array)
    when :map then score_items(value.values, args[0], outgoing: outgoing) if value.is_a?(Hash)
    when :binary then 3 if value.is_a?(String) || (outgoing && value.is_a?(FileUpload))
    else 3 if primitive?(value, kind)
    end
  end

  def score_items(items, schema, outgoing:)
    score = 2
    items.each do |item|
      match = score(item, schema, outgoing: outgoing)
      return unless match

      score += match
    end
    score
  end

  def tag_value(value, tag)
    if value.is_a?(Record)
      field = value.class::FIELDS.find { |_, (wire, _)| wire == tag }
      field && value.__values[field.first]
    elsif value.is_a?(Hash)
      value.fetch(tag) { value[tag.to_sym] }
    end
  end

  def intersection(value, schemas, mode:)
    if value.is_a?(Hash)
      # Each object contributes its own known fields to the combined value.
      schemas.each_with_object({}) do |schema, merged|
        part = convert(value, schema, mode: mode)
        merged.merge!(part.is_a?(Record) ? part.to_h : part)
      end.freeze
    else
      convert(value, best_match(value, schemas, outgoing: mode != :decode), mode: mode)
    end
  end

  class Record
    FIELDS = {}.freeze
    EXTRA = nil

    def initialize(**values)
      @__values = {}
      self.class::FIELDS.each_key do |name|
        value = values.fetch(name, UNSET)
        if value.equal?(UNSET)
          instance_variable_set("@#{name}", nil)
        else
          value = Codec.immutable(value)
          @__values[name] = value
          instance_variable_set("@#{name}", value)
        end
      end
      @__values.freeze
      freeze
    end

    def self.from_h(hash)
      Codec.expect(hash.is_a?(Hash), false, "an object")
      values = {}
      self::FIELDS.each do |name, (wire, schema)|
        value = __lookup(hash, wire, name, outgoing: false)
        values[name] = Codec.decode(value, schema) unless value.equal?(UNSET)
      end
      new(**values)
    end

    def to_h
      self.class.__encode(self, mode: :export)
    end

    def ==(other)
      other.instance_of?(self.class) && other.__values == @__values
    end

    def eql?(other)
      other.instance_of?(self.class) && other.__values.eql?(@__values)
    end

    def hash
      [self.class, @__values].hash
    end

    def inspect
      fields = @__values.map do |name, value|
        shown = self.class::FIELDS.fetch(name)[4] ? "[FILTERED]" : value.inspect
        "#{name}=#{shown}"
      end
      "#<#{([self.class.name] + fields).join(' ')}>"
    end

    def __values
      @__values
    end

    def self.__lookup(hash, wire, name, outgoing:)
      return hash[wire] if hash.key?(wire)
      return hash[wire.to_sym] if hash.key?(wire.to_sym)
      return hash.fetch(name) { hash.fetch(name.to_s, UNSET) } if outgoing

      UNSET
    end

    def self.__encode(value, mode:)
      Codec.expect(value.is_a?(self) || value.is_a?(Hash), true, "an object for #{name}")
      result = {}
      if mode == :encode && value.is_a?(Hash) && self::EXTRA
        known = self::FIELDS.flat_map { |name, (wire, _)| [name.to_s, wire] }
        value.each do |name, item|
          wire = name.to_s
          result[wire] = Codec.encode(item, self::EXTRA) unless known.include?(wire)
        end
      end
      self::FIELDS.each do |name, (wire, schema, _, read_only)|
        next if mode == :encode && read_only

        item = value.is_a?(self) ? value.__values.fetch(name, UNSET) : __lookup(value, wire, name, outgoing: true)
        result[wire] = Codec.encode(item, schema, mode: mode) unless item.equal?(UNSET)
      end
      result
    end

    def self.__score(value, outgoing:)
      return 10 if value.is_a?(self)
      return unless value.is_a?(Hash)

      score = 2
      self::FIELDS.each do |name, (wire, schema, required, read_only)|
        next if outgoing && read_only

        item = __lookup(value, wire, name, outgoing: outgoing)
        if item.equal?(UNSET)
          return if required
        else
          match = Codec.score(item, schema, outgoing: outgoing)
          return unless match

          score += match + 1
        end
      end
      score
    end
  end
end
