class FileUpload
  attr_reader :data, :filename, :content_type

  def initialize(data_or_io, filename:, content_type: "application/octet-stream")
    @filename = Multipart.header_value(filename).dup.freeze
    @content_type = Multipart.header_value(content_type).dup.freeze
    data = if data_or_io.is_a?(String)
      data_or_io
    elsif data_or_io.respond_to?(:read)
      data_or_io.binmode if data_or_io.respond_to?(:binmode)
      data_or_io.read
    end
    raise ArgumentError, "Expected upload bytes or a readable IO" unless data.is_a?(String)

    @data = data.b.freeze
    freeze
  end

  def inspect
    "#<#{self.class.name} filename=#{filename.inspect} content_type=#{content_type.inspect}>"
  end
end

module Multipart
  module_function

  def header_value(value)
    unless value.is_a?(String) && !value.empty? && !value.b.match?(/[\x00-\x1f\x7f]/n)
      raise ArgumentError, "Invalid multipart header value"
    end

    value
  end

  def quoted(value)
    header_value(value).gsub(/["\\]/) { |char| "\\#{char}" }
  end

  def encode(fields)
    raise ArgumentError, "Expected an object for a multipart request" unless fields.is_a?(Hash)

    parts = fields.flat_map do |name, value|
      values = value.is_a?(Array) ? value : [value]
      values.map { |item| part(name.to_s, item) }
    end
    boundary = loop do
      candidate = "forge-#{SecureRandom.hex(24)}"
      break candidate unless parts.any? { |header, bytes| header.include?(candidate) || bytes.include?(candidate) }
    end
    output = StringIO.new(String.new(encoding: Encoding::BINARY))
    parts.each do |header, bytes|
      output << "--#{boundary}\r\n" << header << "\r\n\r\n" << bytes << "\r\n"
    end
    output << "--#{boundary}--\r\n"
    [output.string, "multipart/form-data; boundary=#{boundary}"]
  end

  def part(name, value)
    header = "Content-Disposition: form-data; name=\"#{quoted(name)}\""
    case value
    when FileUpload
      header << "; filename=\"#{quoted(value.filename)}\"\r\nContent-Type: #{value.content_type}"
      [header.b, value.data]
    when Hash, Array
      [header.b << "\r\nContent-Type: application/json", JSON.generate(value).b]
    else
      [header.b, value.to_s.b]
    end
  end
end
