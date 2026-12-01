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
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://127.0.0.1/image.png") == null,
                "IPv4 loopback literals should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://10.0.0.8/image.png") == null,
                "private IPv4 literals should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://100.64.0.1/image.png") == null,
                "carrier-grade NAT IPv4 literals should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://2130706433/image.png") == null,
                "numeric IPv4 aliases of loopback should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://169.254.1.2/image.png") == null,
                "IPv4 link-local literals should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://[::1]/image.png") == null,
                "IPv6 loopback literals should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://[fe80::1]/image.png") == null,
                "IPv6 link-local literals should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://[fd00::1]/image.png") == null,
                "IPv6 unique-local literals should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://[::ffff:10.0.0.8]/image.png") == null,
                "IPv4-mapped private IPv6 literals should be rejected");
        check("https://[2606:4700:4700::1111]/image.png".equals(
                        MarkdownImagePolicy.normalizeHttpsUrl("https://[2606:4700:4700::1111]/image.png")),
                "public IPv6 literals should remain supported");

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
        check(MarkdownImagePolicy.resolveHttpsRedirect(
                        "https://example.com/start", "https://127.0.0.1/image.png") == null,
                "HTTPS redirects to loopback should be rejected");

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
