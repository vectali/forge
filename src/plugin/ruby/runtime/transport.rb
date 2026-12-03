class Transport
  REDIRECT_CODES = [301, 302, 303, 307, 308].freeze
  MAX_REDIRECTS = 5
  HEADER_NAME = /\A[!#$%&'*+.^_`|~0-9A-Za-z-]+\z/
  UNSAFE_HEADER_VALUE = /[\x00-\x08\x0a-\x1f\x7f]/n

  def initialize(base_url:, bearer_token:, api_key:, api_key_header:, default_headers:, timeout:, allow_redirects:)
    @base_url = URI.parse(base_url.to_s)
    unless http_uri?(@base_url) && !@base_url.query && !@base_url.fragment
      raise ArgumentError, "base_url must be an absolute HTTP or HTTPS URL without credentials, query or fragment"
    end

    validate_path(@base_url.path)
    @headers = {}
    default_headers.each { |name, value| set_header(@headers, name, value) }
    if bearer_token || (api_key && !api_key_header)
      set_header(@headers, "Authorization", "Bearer #{bearer_token || api_key}")
    end
    set_header(@headers, api_key_header, api_key) if api_key && api_key_header
    @headers = Codec.immutable(@headers)
    @timeout = timeout
    @allow_redirects = allow_redirects
  rescue URI::InvalidURIError
    raise ArgumentError, "Invalid base_url", cause: nil
  end

  def call(request_class, request, kwargs)
    operation = request_class::OPERATION
    if request.nil?
      request = request_class.new(**kwargs)
    elsif !request.is_a?(request_class) || !kwargs.empty?
      raise ArgumentError, "Pass a #{request_class.name} or keyword arguments"
    end
    values = request.__values
    fields = request_class::FIELDS
    uri = request_uri(operation, values, fields)
    headers = @headers.dup
    operation.fetch(:headers, {}).each do |name, wire|
      value = values[name]
      set_header(headers, wire, simple(Codec.encode(value, fields.fetch(name)[1]))) unless value.nil?
    end
    accept = operation.fetch(:responses, {}).values.flat_map(&:keys).uniq.sort
    headers["accept"] ||= accept.join(", ") unless accept.empty?
    headers["accept-encoding"] ||= "identity"
    body = body_for(operation[:body], values, headers)
    response = exchange(uri, operation.fetch(:method), headers, body)
    result(response, operation)
  end

  def inspect
    "#<#{self.class.name}>"
  end

  private

  def http_uri?(uri)
    uri.is_a?(URI::HTTP) && uri.hostname && !uri.hostname.empty? && !uri.userinfo
  end

  def request_uri(operation, values, fields)
    path_params = operation.fetch(:path_params, {})
    path = operation.fetch(:path).gsub(/\{([^{}]+)\}/) do
      name = path_params.fetch(Regexp.last_match(1))
      value = values[name]
      raise ArgumentError, "Path parameters must have a value" if value.nil?

      simple(Codec.encode(value, fields.fetch(name)[1])) { |item| path_component(item) }
    end
    uri = @base_url.dup
    uri.path = @base_url.path.sub(%r{/+\z}, "") + "/" + path.sub(%r{\A/}, "")
    validate_path(uri.path)
    query = operation.fetch(:query, {}).flat_map do |name, (wire, exploded)|
      value = values[name]
      value.nil? ? [] : form_pairs(wire, Codec.encode(value, fields.fetch(name)[1]), exploded)
    end
    uri.query = URI.encode_www_form(query) unless query.empty?
    uri
  end

  # Check each decoded layer as intermediaries can interpret escaped slashes,
  # backslashes and dots differently.
  def validate_path(path)
    path = path.b
    16.times do
      if path.match?(/[\x00-\x1f\x7f\\]/n) || path.split("/").any? { |part| part == "." || part == ".." }
        raise ArgumentError, "Unsafe URL path"
      end
      decoded = path.gsub(/%([a-f0-9]{2})/in) { Regexp.last_match(1).to_i(16).chr(Encoding::BINARY) }
      return if decoded == path

      path = decoded
    end
    raise ArgumentError, "Too many escape layers in URL path"
  end

  def path_component(value)
    value = value.to_s
    raise ArgumentError, "Path parameters must not be empty" if value.empty?

    validate_path(value)
    value.b.gsub(/[^a-zA-Z0-9_.~-]/n) { |char| format("%%%02X", char.ord) }
  end

  def simple(value, &encode)
    encode ||= ->(item) { item.to_s }
    case value
    when Array then value.map(&encode).join(",")
    when Hash then value.flat_map { |key, item| [encode.call(key), encode.call(item)] }.join(",")
    else encode.call(value)
    end
  end

  def form_pairs(name, value, exploded)
    if exploded && value.is_a?(Array)
      value.map { |item| [name, item.to_s] }
    elsif exploded && value.is_a?(Hash)
      value.map { |key, item| [key.to_s, item.to_s] }
    else
      [[name, simple(value)]]
    end
  end

  def set_header(headers, name, value)
    name = name.to_s
    value = value.to_s
    unless HEADER_NAME.match?(name) && !UNSAFE_HEADER_VALUE.match?(value.b)
      raise ArgumentError, "Invalid HTTP header"
    end

    headers[name.downcase] = value
  end

  def body_for(body, values, headers)
    return unless body

    selected = values[body[:content_type]]
    type = selected || body.fetch(:default)
    media = body.fetch(:media)
    kind, schema = media[type] || find_media(media, type)
    raise ArgumentError, "Unsupported request content type" unless kind

    if body[:fields]
      value = body[:fields].each_with_object({}) do |(name, (wire, field_schema)), object|
        object[wire] = Codec.encode(values[name], field_schema) if values.key?(name)
      end
    else
      return unless values.key?(body[:parameter])

      value = Codec.encode(values[body[:parameter]], schema)
    end
    case kind
    when :json
      set_header(headers, "Content-Type", type)
      JSON.generate(value)
    when :multipart
      bytes, content_type = Multipart.encode(value)
      set_header(headers, "Content-Type", content_type)
      bytes
    when :form
      raise ArgumentError, "Expected an object for a form request" unless value.is_a?(Hash)

      set_header(headers, "Content-Type", type)
      URI.encode_www_form(value.flat_map { |name, item| form_pairs(name, item, true) })
    when :raw
      if value.is_a?(FileUpload)
        headers["content-type"] ||= type == "*/*" ? value.content_type : type
        value.data
      else
        raise ArgumentError, "Expected bytes for a raw request" unless value.is_a?(String)

        headers["content-type"] ||= type
        value
      end
    end
  end

  def exchange(uri, method, headers, body)
    (MAX_REDIRECTS + 1).times do |redirects|
      request = Net::HTTPGenericRequest.new(method, !body.nil?, method != "HEAD", uri, headers)
      request.body = body unless body.nil?
      http = Net::HTTP.new(uri.hostname, uri.port, nil)
      http.use_ssl = uri.scheme == "https"
      http.open_timeout = http.read_timeout = http.write_timeout = @timeout
      http.max_retries = 0
      response = http.start { |connection| connection.request(request) }

      status = response.code.to_i
      return response unless @allow_redirects && REDIRECT_CODES.include?(status) && redirects < MAX_REDIRECTS

      next_uri = redirect_uri(uri, response["location"])
      return response unless next_uri

      if method != "HEAD" && (status == 303 || ([301, 302].include?(status) && method == "POST"))
        method = "GET"
        body = nil
        headers = headers.reject { |name, _| ["content-type", "content-length", "transfer-encoding"].include?(name) }
      end
      uri = next_uri
    end
  rescue IOError, SystemCallError, SocketError, Timeout::Error, Net::HTTPBadResponse, OpenSSL::SSL::SSLError => error
    raise TransportError, "HTTP transport failed (#{error.class})"
  end

  def redirect_uri(current, location)
    return unless location && !location.empty?

    reference = URI.parse(location)
    validate_path(reference.path || "")
    target = current.merge(reference)
    return unless http_uri?(target)

    # Keep every header and request body on the original origin.
    return unless target.scheme == current.scheme && target.hostname.casecmp?(current.hostname) && target.port == current.port

    target.fragment = nil
    target
  rescue URI::Error, ArgumentError
    nil
  end

  def result(response, operation)
    status = response.code.to_i
    body = response.body || "".b
    content_type = response["content-type"]
    headers = response.to_hash
    if (200..299).cover?(status)
      media = status_entry(operation.fetch(:responses, {}), status)
      return nil if response.body.nil? || status == 205 || media == {}

      schema = response_schema(media, content_type)
      if schema && schema != :binary_response
        Codec.decode(JSON.parse(body), schema)
      elsif media.nil? && json_media?(content_type)
        Codec.immutable(JSON.parse(body))
      else
        BinaryResponse.new(body: body, status_code: status, content_type: content_type, headers: headers)
      end
    else
      media = status_entry(operation.fetch(:errors, {}), status)
      schema = response_schema(media, content_type)
      details = error_details(body, schema)
      error = status == 429 ? RateLimitError : ApiError
      raise error.new(status_code: status, body: body, headers: headers, details: details)
    end
  rescue JSON::ParserError
    raise DecodeError, "Invalid JSON response", cause: nil
  end

  def status_entry(entries, status)
    entries[status.to_s] || entries["#{status / 100}XX"] || entries["default"]
  end

  def response_schema(media, content_type)
    return if media.nil? || media.empty?
    return media.values.first if content_type.nil? && media.size == 1

    find_media(media, content_type)
  end

  def find_media(media, content_type)
    return unless content_type

    exact = media.find { |name, _| name.strip.casecmp?(content_type.strip) }
    return exact.last if exact

    type = content_type.split(";", 2).first.to_s.strip.downcase
    candidates = [type, "#{type.split('/', 2).first}/*", "*/*"]
    candidates.each do |candidate|
      entry = media.find { |name, _| name.split(";", 2).first.to_s.strip.casecmp?(candidate) }
      return entry.last if entry
    end
    nil
  end

  def json_media?(content_type)
    type = content_type.to_s.split(";", 2).first.to_s.strip.downcase
    type == "application/json" || type.end_with?("+json")
  end

  def error_details(body, schema)
    return if schema.nil? || schema == :binary_response || body.empty?

    Codec.decode(JSON.parse(body), schema)
  rescue DecodeError, JSON::ParserError
    nil
  end
end
