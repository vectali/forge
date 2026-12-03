# frozen_string_literal: true

require "socket"
require "widget_store"

def assert(condition, message = "assertion failed")
  raise message unless condition
end

def raises(error_class)
  yield
  raise "Expected #{error_class}"
rescue error_class => error
  error
end

# Parse the request over a real socket and close the connection after each reply.
def serve(server, status, body, headers = {}, after: nil, &check)
  thread = Thread.new do
    after&.join
    socket = server.accept
    begin
      socket.binmode
      method, path, = socket.gets("\r\n").split
      request_headers = {}
      while (line = socket.gets("\r\n")) != "\r\n"
        name, value = line.split(":", 2)
        request_headers[name.downcase] = value.strip
      end
      bytes = socket.read(request_headers.fetch("content-length", "0").to_i)
      check&.call(method, path, request_headers, bytes)
      socket.write("HTTP/1.1 #{status} reply\r\nConnection: close\r\nContent-Length: #{body.bytesize}\r\n")
      headers.each { |name, value| socket.write("#{name}: #{value}\r\n") }
      socket.write("\r\n")
      socket.write(body)
    ensure
      socket.close
    end
  end
  thread.report_on_exception = false
  thread
end

def exchange(server, status, body, headers = {}, check: nil, after: nil)
  thread = serve(server, status, body, headers, after: after, &check)
  yield
ensure
  if thread
    raise "No request received" unless thread.join(5)
  end
end

if defined?(RubyVM::InstructionSequence)
  Dir.glob("lib/**/*.rb").sort.each { |file| RubyVM::InstructionSequence.compile_file(file) }
end
spec = Gem::Specification.load("widget_store.gemspec")
assert(spec.version.to_s == "1.2.3.pre.beta.1" && spec.runtime_dependencies.empty?)

data = "\xff\x00\r\n".b
widget = {
  "widget_id" => 9_007_199_254_740_993,
  "format" => "future",
  "note" => nil,
  "bytes" => [data].pack("m0"),
  "values" => [1, "two"],
  "related" => [{"widget_id" => 2, "format" => "svg"}],
  "owners" => {"lead" => {"displayName" => "Ada", "serverValue" => "set by server", "new" => true}},
  "shape" => {"kind" => "circle", "radius" => 2, "new" => true},
  "bestShape" => {"kind" => "rectangle", "width" => 5},
  "composite" => {"name" => "Ring", "kind" => "circle", "radius" => 8, "new" => true},
  "numbersOrStrings" => ["first", "second"],
  "new" => true
}
json = {"Content-Type" => "application/json; charset=utf-8"}
reference = WidgetStore::WidgetsWidget.from_h(widget)
assert(reference == WidgetStore::WidgetsWidget.from_h(widget))
assert(reference.hash == WidgetStore::WidgetsWidget.from_h(widget).hash)
assert(reference.frozen? && reference.values.frozen? && reference.format.frozen?)
assert(reference.bytes == data && reference.bytes.encoding == Encoding::BINARY)
assert(reference.values == [1, "two"])
assert(reference.note.nil? && reference.to_h.key?("note"))
assert(!reference.to_h.key?("new") && !reference.related.first.to_h.key?("note"))
assert(reference.related.first.widget_id == 2)
assert(reference.owners["lead"].display_name == "Ada")
assert(reference.to_h["owners"]["lead"] == {"displayName" => "Ada", "serverValue" => "set by server"})
assert(reference.shape.is_a?(WidgetStore::WidgetsCircle) && reference.shape.radius == 2)
assert(reference.best_shape.is_a?(WidgetStore::WidgetsRectangle) && reference.best_shape.width == 5)
assert(reference.composite.name == "Ring" && reference.composite.radius == 8)
assert(!reference.composite.to_h.key?("new") && reference.numbers_or_strings == ["first", "second"])
assert(WidgetStore::Format::SVG == "svg")
assert(WidgetStore::Format.parse("future") == "future")
assert(reference.inspect.include?("widget_id=9007199254740993"))

server = TCPServer.new("127.0.0.1", 0)
outside = TCPServer.new("127.0.0.1", 0)
begin
  base_url = "http://127.0.0.1:#{server.addr[1]}/v1"
  outside_url = "http://127.0.0.1:#{outside.addr[1]}/collect"
  client = WidgetStore::Client.new(base_url: base_url, bearer_token: "private-token", timeout: 2)
  assert(!client.inspect.include?("private-token"))

  check = lambda do |method, path, headers, bytes|
    assert(method == "GET" && bytes.empty?)
    uri = URI.parse(path)
    assert(uri.path == "/v1/widgets/a%2Fb%20%3F%23")
    assert(URI.decode_www_form(uri.query).sort == [
      ["joined", "x,y"], ["label", "a"], ["label", "b"], ["name", "a/b"], ["owner & team", "Ops"]
    ])
    assert(headers["authorization"] == "Bearer private-token")
  end
  exchange(server, 200, JSON.generate(widget), json, check: check) do
    result = client.widgets.get(widget_id: "a/b ?#", label: ["a", "b"], joined: ["x", "y"], filter: {name: "a/b"}, owner_team: "Ops")
    assert(result == reference)
  end

  ["..", "%2e%2e", "%252e%252e%2fother", "x/../y", "x\\..\\y", ".", ""].each do |segment|
    raises(ArgumentError) { client.widgets.get(widget_id: segment) }
  end

  check = lambda do |method, path, headers, bytes|
    assert(method == "POST" && path == "/v1/widgets")
    assert(headers["idempotency-key"] == "create-1")
    assert(JSON.parse(bytes) == {
      "displayName" => "Example", "note" => nil, "content" => [data].pack("m0"),
      "owner" => {"displayName" => "Ada"}, "secret" => "hidden"
    })
  end
  request = WidgetStore::WidgetsCreateRequest.new(
    display_name: "Example", note: nil, content: data, owner: reference.owners["lead"],
    secret: "hidden", idempotency_key: "create-1"
  )
  assert(!request.inspect.include?("hidden"))
  assert(!WidgetStore::WidgetsCreateRequest.new(display_name: "Example").to_h.key?("note"))
  exchange(server, 201, JSON.generate(widget), json, check: check) do
    assert(client.widgets.create(request) == reference)
  end
  raises(ArgumentError) { client.widgets.create(request, display_name: "redundant") }
  raises(ArgumentError) { client.widgets.create }
  exchange(server, 202, '{"jobId":"42"}', {"Content-Type" => "application/vnd.widget+json"}) do
    assert(client.widgets.create(display_name: "queued").job_id == "42")
  end

  check = lambda do |method, path, _, bytes|
    assert(method == "PATCH" && path == "/v1/widgets/old")
    assert(JSON.parse(bytes) == {"widget-id" => "new"})
  end
  exchange(server, 204, "", check: check) do
    assert(client.widgets.update(widget_id: "old", body: {"widget-id" => "new"}).nil?)
  end

  exchange(server, 204, "", check: ->(_, path, *) { assert(path == "/v1/widgets/archive") }) do
    assert(client.widgets.archive.nil?)
  end
  exchange(server, 204, "", check: ->(_, path, *) { assert(path == "/v1/widgets/archive/restore") }) do
    assert(client.widgets.archive_group.restore.nil?)
  end

  check = lambda do |_, path, headers, body|
    assert(path == "/v1/widgets/decorations" && headers["content-type"] == "application/json")
    assert(JSON.parse(body) == {"displayName" => "Gift", "paper" => "blue"})
  end
  exchange(server, 204, "", check: check) do
    assert(client.widgets.decorate(body: {display_name: "Gift", paper: "blue"}).nil?)
  end
  exchange(server, 204, "", check: ->(_, _, _, body) { assert(body.empty?) }) do
    assert(client.widgets.decorate.nil?)
  end

  upload = WidgetStore::FileUpload.new(StringIO.new(data), filename: 'a"b.dat', content_type: "application/octet-stream")
  raises(ArgumentError) { WidgetStore::FileUpload.new(data, filename: "file\r\nInjected: true") }
  raises(ArgumentError) { WidgetStore::FileUpload.new(data, filename: "file\0.dat") }
  raises(ArgumentError) { WidgetStore::FileUpload.new(data, filename: "file", content_type: "text/plain\nX-Bad: hi") }
  check = lambda do |method, path, headers, body|
    assert(method == "POST" && path == "/v1/files")
    assert(headers["authorization"] == "Bearer private-token")
    assert(headers["idempotency-key"] == "upload-1")
    boundary = headers["content-type"][/\Amultipart\/form-data; boundary=(.+)\z/, 1]
    assert(boundary && body.end_with?("--#{boundary}--\r\n"))
    assert(body.include?(%Q(name="file"; filename="a\\"b.dat"\r\nContent-Type: application/octet-stream\r\n\r\n).b + data))
    assert(body.scan('name="labels"').length == 2)
  end
  exchange(server, 204, "", check: check) do
    assert(client.upload(file: upload, idempotency_key: "upload-1", labels: ["one", "two"]).nil?)
  end

  exchange(server, 204, "", check: ->(_, _, headers, bytes) { assert(headers["content-type"] == "application/octet-stream" && bytes == data) }) do
    client.replace_file(body: data, content_type: "application/octet-stream")
  end
  exchange(server, 204, "", check: ->(_, _, headers, bytes) { assert(headers["content-type"] == "application/json" && bytes == "[1,2]") }) do
    client.replace_file(body: [1, 2])
  end

  {"svg" => "image/svg+xml", "pdf" => "application/pdf"}.each do |format, media|
    exchange(server, 200, data, {"Content-Type" => media, "X-Request-ID" => "example"}) do
      reply = client.download(format: format)
      assert(reply.is_a?(WidgetStore::BinaryResponse) && reply.body == data)
      assert(reply.status_code == 200 && reply.body.encoding == Encoding::BINARY)
      assert(reply.content_type == media && reply.headers["x-request-id"] == ["example"])
    end
  end
  exchange(server, 200, "", {"Content-Type" => "application/pdf"}) do
    assert(client.download(format: "pdf").body.empty?)
  end

  exchange(server, 429, '{"code":"slow","new":true}', {"Content-Type" => "application/problem+json", "Retry-After" => "10"}) do
    error = raises(WidgetStore::RateLimitError) { client.widgets.get(widget_id: "1") }
    assert(error.is_a?(WidgetStore::ApiError) && error.status_code == 429)
    assert(error.details.is_a?(WidgetStore::WidgetsProblem) && error.details.code == "slow")
    assert(error.headers["retry-after"] == ["10"] && !error.message.include?("slow"))
  end
  exchange(server, 404, "private response", {"Content-Type" => "text/plain"}) do
    error = raises(WidgetStore::ApiError) { client.widgets.get(widget_id: "1") }
    assert(error.details.nil? && error.body == "private response" && !error.message.include?("private response"))
  end
  exchange(server, 503, '{"code":"offline"}', json) do
    assert(raises(WidgetStore::ApiError) { client.widgets.get(widget_id: "1") }.details.code == "offline")
  end
  exchange(server, 502, "malformed", json) do
    assert(raises(WidgetStore::ApiError) { client.widgets.get(widget_id: "1") }.details.nil?)
  end

  exchange(server, 302, "", {"Location" => "/elsewhere"}) do
    assert(raises(WidgetStore::ApiError) { client.health }.status_code == 302)
  end
  redirects = WidgetStore::Client.new(
    base_url: base_url, api_key: "secret-api-key", api_key_header: "X-API-Key",
    default_headers: {"Cookie" => "private"}, allow_redirects: true, timeout: 2
  )
  exchange(server, 307, "", {"Location" => outside_url}) do
    assert(raises(WidgetStore::ApiError) { redirects.health }.status_code == 307)
  end
  assert(IO.select([outside], nil, nil, 0).nil?, "Cross-origin redirect was followed")
  first = serve(server, 302, "", {"Location" => "/v1/status"})
  verify_redirect = lambda do |_, path, headers, _bytes|
    assert(path == "/v1/status" && headers["x-api-key"] == "secret-api-key")
  end
  exchange(server, 200, '{"ok":true,"future":1}', json, check: verify_redirect, after: first) do
    health = redirects.health
    assert(health.is_a?(WidgetStore::Health) && health.ok && health.to_h == {"ok" => true})
  end
  first.join
ensure
  [server, outside].each(&:close)
end
