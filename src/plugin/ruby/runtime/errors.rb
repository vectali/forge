class ApiError < StandardError
  attr_reader :status_code, :body, :headers, :details

  def initialize(status_code:, body:, headers:, details: nil)
    @status_code = status_code
    @body = body.b.freeze
    @headers = Codec.immutable(headers)
    @details = details
    super("API request failed with HTTP #{status_code}")
  end
end

class RateLimitError < ApiError; end

class TransportError < StandardError; end

class DecodeError < StandardError; end
