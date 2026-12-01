package com.dikaofcx.dcode;

import java.net.Inet6Address;
import java.net.InetAddress;
import java.net.UnknownHostException;

public final class MarkdownImagePolicyTest {
    public static void main(String[] args) throws Exception {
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
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://localhost./image.png") == null,
                "root-dot localhost image URL should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://images.local/image.png") == null,
                "local-network name should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://images.local./image.png") == null,
                "root-dot local-network name should be rejected");
        check(MarkdownImagePolicy.normalizeHttpsUrl("https://example.com./image.png") == null,
                "absolute root-dot hostnames should be rejected to avoid TLS-name ambiguity");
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
                        MarkdownImagePolicy.normalizeHttpsUrl(
                                "https://[2606:4700:4700::1111]/image.png")),
                "public IPv6 literals should remain supported");

        check(MarkdownImagePolicy.isPublicAddress(ipv4(8, 8, 8, 8)),
                "public IPv4 should pass address classification");
        check(MarkdownImagePolicy.isPublicAddress(ipv6("2606:4700:4700::1111")),
                "public IPv6 should pass address classification");
        check(!MarkdownImagePolicy.isPublicAddress(ipv4(192, 0, 2, 1)),
                "IPv4 documentation addresses should not be treated as public");
        check(!MarkdownImagePolicy.isPublicAddress(ipv4(198, 18, 0, 1)),
                "IPv4 benchmarking addresses should not be treated as public");
        check(!MarkdownImagePolicy.isPublicAddress(ipv4(203, 0, 113, 8)),
                "IPv4 documentation addresses should not be treated as public");
        check(!MarkdownImagePolicy.isPublicAddress(ipv6("2001:db8::1")),
                "IPv6 documentation addresses should not be treated as public");
        check(!MarkdownImagePolicy.isPublicAddress(ipv6("2002:c000:0201::1")),
                "IPv6 6to4 transition addresses should not be treated as public");
        check(!MarkdownImagePolicy.isPublicAddress(ipv4MappedIpv6(8, 8, 8, 8)),
                "IPv4-mapped IPv6 should not bypass public-address classification");

        int[] resolutionCalls = {0};
        InetAddress[] publicAnswers = MarkdownImagePolicy.resolvePublicAddresses(
                "images.example", host -> {
                    resolutionCalls[0]++;
                    check("images.example".equals(host), "DNS should receive the parsed hostname");
                    return new InetAddress[] {ipv4(8, 8, 8, 8), ipv6("2606:4700:4700::1111")};
                });
        check(publicAnswers != null && publicAnswers.length == 2,
                "all-public DNS answers should be accepted and pinned");
        check(resolutionCalls[0] == 1,
                "the DNS answers used for validation must be resolved exactly once");
        check(MarkdownImagePolicy.resolvePublicAddresses("images.example", host ->
                        new InetAddress[] {ipv4(8, 8, 8, 8), ipv4(10, 0, 0, 8)}) == null,
                "a mixed public/private DNS response should fail closed");
        check(MarkdownImagePolicy.resolvePublicAddresses("images.example", host ->
                        new InetAddress[] {ipv4(127, 0, 0, 1)}) == null,
                "a hostname resolving to loopback should fail closed");
        check(MarkdownImagePolicy.resolvePublicAddresses("images.example", host ->
                        new InetAddress[0]) == null,
                "an empty DNS response should fail closed");
        check(MarkdownImagePolicy.resolvePublicAddresses("images.example", host -> {
                    throw new UnknownHostException("test DNS failure");
                }) == null,
                "DNS errors should fail closed");
        check(MarkdownImagePolicy.resolvePublicAddresses("images.example", host -> {
                    InetAddress[] tooMany = new InetAddress[MarkdownImagePolicy.MAX_DNS_ADDRESSES + 1];
                    for (int i = 0; i < tooMany.length; i++) tooMany[i] = ipv4(8, 8, 8, 8);
                    return tooMany;
                }) == null,
                "excessive DNS answer sets should fail closed");
        check(MarkdownImagePolicy.resolvePublicAddresses("[2606:4700:4700::1111]", host -> {
                    check("2606:4700:4700::1111".equals(host),
                            "IPv6 brackets should be removed before address resolution");
                    return new InetAddress[] {ipv6("2606:4700:4700::1111")};
                }) != null,
                "a public IPv6 literal should resolve as a vetted address");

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
        check(MarkdownImagePolicy.resolveHttpsRedirect(
                        "https://example.com/start", "https://images.local./image.png") == null,
                "HTTPS redirects to root-dot local hosts should be rejected");

        check(MarkdownImagePolicy.isSupportedContentType("image/png"), "PNG should be supported");
        check(MarkdownImagePolicy.isSupportedContentType("Image/JPEG; charset=binary"),
                "JPEG MIME type should be case-insensitive and allow parameters");
        check(MarkdownImagePolicy.isSupportedContentType("image/webp"), "WebP should be supported");
        check(!MarkdownImagePolicy.isSupportedContentType("image/svg+xml"),
                "active SVG content should not be decoded");
        check(!MarkdownImagePolicy.isSupportedContentType("text/html"),
                "HTML responses should not be decoded as images");
        check(MarkdownImagePolicy.isAllowedContentLength(-1),
                "the standard unknown response length should be streamed with a bound");
        check(!MarkdownImagePolicy.isAllowedContentLength(-2),
                "invalid negative response lengths should be rejected");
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
        check(MarkdownImagePolicy.sampleSize(Integer.MAX_VALUE, Integer.MAX_VALUE) == (1 << 21),
                "maximum reported dimensions should not overflow the sample-size calculation");
        check(MarkdownImagePolicy.sampleSize(0, 3000) == 1, "invalid dimensions should be safe");

        System.out.println("Markdown image URL, DNS, redirect, content type, and decode policy tests passed");
    }

    private static InetAddress ipv4(int first, int second, int third, int fourth) {
        try {
            return InetAddress.getByAddress(new byte[] {
                    (byte) first, (byte) second, (byte) third, (byte) fourth});
        } catch (UnknownHostException impossible) {
            throw new AssertionError(impossible);
        }
    }

    private static InetAddress ipv6(String literal) {
        try {
            return InetAddress.getByName(literal);
        } catch (UnknownHostException invalidTestLiteral) {
            throw new AssertionError(invalidTestLiteral);
        }
    }

    private static InetAddress ipv4MappedIpv6(int first, int second, int third, int fourth) {
        byte[] address = new byte[16];
        address[10] = (byte) 0xff;
        address[11] = (byte) 0xff;
        address[12] = (byte) first;
        address[13] = (byte) second;
        address[14] = (byte) third;
        address[15] = (byte) fourth;
        try {
            return Inet6Address.getByAddress(null, address, -1);
        } catch (UnknownHostException impossible) {
            throw new AssertionError(impossible);
        }
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
}
