package com.dikaofcx.dcode;

public final class MarkdownImagePolicyTest {
    public static void main(String[] args) {
        check("https://example.com/image.png".equals(
                        MarkdownImagePolicy.normalizeHttpsUrl("https://example.com/image.png")),
                "HTTPS URL should be accepted");
        check(MarkdownImagePolicy.normalizeHttpsUrl("http://example.com/image.png") == null,
                "cleartext HTTP should not be fetched");
        check(MarkdownImagePolicy.normalizeHttpsUrl("javascript:alert(1)") == null,
                "script URL should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("file:///etc/passwd") == null,
                "file URL should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://user@example.com/image.png") == null,
                "credential-bearing URL should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://localhost/image.png") == null,
                "localhost image URL should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://images.local/image.png") == null,
                "local-network name should be rejected");

        check("https://cdn.example.com/image.png".equals(
                        MarkdownImagePolicy.resolveHttpsRedirect(
                                "https://example.com/start", "https://cdn.example.com/image.png")),
                "HTTPS redirect to a CDN should be accepted");
        check("https://example.com/image.png".equals(
                        MarkdownImagePolicy.resolveHttpsRedirect(
                                "https://example.com/start", "/image.png")),
                "relative HTTPS redirect should be resolved");
        check(MarkdownImagePolicy.resolveHttpsRedirect(
                        "https://example.com/start", "http://example.com/image.png") == null,
                "redirect to cleartext HTTP should be rejected");
        check(MarkdownImagePolicy.resolveHttpsRedirect(
                        "https://example.com/start", "https://user@example.com/image.png") == null,
                "credential-bearing redirect should be rejected");

        check(MarkdownImagePolicy.isSupportedContentType("image/png"), "PNG should be supported");
        check(MarkdownImagePolicy.isSupportedContentType("Image/JPEG; charset=binary"),
                "JPEG MIME type should be case-insensitive and allow parameters");
        check(MarkdownImagePolicy.isSupportedContentType("image/webp"), "WebP should be supported");
        check(!MarkdownImagePolicy.isSupportedContentType("image/svg+xml"),
                "active SVG content should not be decoded");
        check(!MarkdownImagePolicy.isSupportedContentType("text/html"),
                "HTML responses should not be decoded as images");
        check(MarkdownImagePolicy.isAllowedContentLength(-1), "unknown response length should be streamed with a bound");
        check(MarkdownImagePolicy.isAllowedContentLength(MarkdownImagePolicy.MAX_IMAGE_BYTES),
                "response at the byte limit should be accepted");
        check(!MarkdownImagePolicy.isAllowedContentLength(0), "empty image response should be rejected");
        check(!MarkdownImagePolicy.isAllowedContentLength(MarkdownImagePolicy.MAX_IMAGE_BYTES + 1L),
                "oversized response should be rejected");

        check(MarkdownImagePolicy.sampleSize(800, 600) == 1, "small images should not be sampled");
        check(MarkdownImagePolicy.sampleSize(2800, 1200) == 2, "wide images should be sampled");
        check(MarkdownImagePolicy.sampleSize(1200, 3000) == 4, "tall images should be sampled");
        check(MarkdownImagePolicy.sampleSize(100_000, 1_500) == 128,
                "extreme dimensions should be sampled far enough to remain bounded");
        check(MarkdownImagePolicy.sampleSize(0, 3000) == 1, "invalid dimensions should be safe");

        System.out.println("Markdown image URL, redirect, content type, and decode policy tests passed");
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
}
