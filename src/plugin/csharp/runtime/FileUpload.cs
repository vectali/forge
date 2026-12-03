using global::System;
using global::System.IO;
using global::System.Net;
using global::System.Net.Http;
using global::System.Net.Http.Headers;
using global::System.Threading;
using global::System.Threading.Tasks;

namespace ForgeSdk;

/// <summary>A multipart file. The caller owns an input stream and keeps it open while the request runs.</summary>
public sealed class FileUpload
{
    private readonly byte[]? _data;
    private readonly Stream? _stream;

    public FileUpload(byte[] data, string fileName, string contentType = "application/octet-stream")
        : this(fileName, contentType) => _data = data ?? throw new ArgumentNullException(nameof(data));

    public FileUpload(Stream stream, string fileName, string contentType = "application/octet-stream")
        : this(fileName, contentType)
    {
        ArgumentNullException.ThrowIfNull(stream);
        if (!stream.CanRead)
            throw new ArgumentException("The upload stream must be readable.", nameof(stream));
        _stream = stream;
    }

    private FileUpload(string fileName, string contentType)
    {
        ArgumentException.ThrowIfNullOrEmpty(fileName);
        Wire.CheckHeaderValue(fileName);
        Wire.CheckHeaderValue(contentType);
        FileName = fileName;
        ContentType = MediaTypeHeaderValue.Parse(contentType).ToString();
    }

    public string FileName { get; }
    public string ContentType { get; }

    internal HttpContent Open()
    {
        HttpContent content = _data is not null ? new ByteArrayContent(_data) : new UploadContent(_stream!);
        content.Headers.ContentType = MediaTypeHeaderValue.Parse(ContentType);
        return content;
    }

    // StreamContent takes ownership of its stream. The caller owns this one.
    private sealed class UploadContent(Stream stream) : HttpContent
    {
        protected override Task SerializeToStreamAsync(Stream target, TransportContext? context) =>
            SerializeToStreamAsync(target, context, CancellationToken.None);

        protected override Task SerializeToStreamAsync(Stream target, TransportContext? context, CancellationToken cancellationToken) =>
            stream.CopyToAsync(target, cancellationToken);

        protected override bool TryComputeLength(out long length)
        {
            length = stream.CanSeek ? stream.Length - stream.Position : 0;
            return stream.CanSeek;
        }
    }
}
