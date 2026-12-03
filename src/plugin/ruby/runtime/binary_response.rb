class BinaryResponse
  attr_reader :body, :status_code, :content_type, :headers

  def initialize(body:, status_code:, content_type:, headers:)
    @body = body.b.freeze
    @status_code = status_code
    @content_type = Codec.immutable(content_type)
    @headers = Codec.immutable(headers)
    freeze
  end
end
