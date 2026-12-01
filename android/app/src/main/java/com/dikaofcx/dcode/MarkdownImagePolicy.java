package com.dikaofcx.dcode;

import java.net.InetAddress;
import java.net.URI;
import java.net.UnknownHostException;
import java.util.Locale;

/** Network and decode limits for user-requested remote Markdown image previews. */
final class MarkdownImagePolicy {
    static final int MAX_IMAGE_BYTES = 4_000_000;
    static final int MAX_DECODED_DIMENSION = 1_400;

    private MarkdownImagePolicy() {}

    static String normalizeHttpsUrl(String value) {
        if (value == null || value.isEmpty()) return null;
        try {
            URI uri = new URI(value);
            String scheme = uri.getScheme();
            String host = uri.getHost();
            if (scheme == null || !"https".equalsIgnoreCase(scheme)
                    || host == null || host.isEmpty() || uri.getUserInfo() != null
                    || uri.isOpaque()) {
                return null;
            }
            String normalizedHost = host.toLowerCase(Locale.ROOT);
            if ("localhost".equals(normalizedHost)
                    || normalizedHost.endsWith(".localhost")
                    || normalizedHost.endsWith(".local")
                    || isUnsafeAddressLiteral(host)) {
                return null;
            }
            return uri.normalize().toASCIIString();
        } catch (Exception ignored) {
            return null;
        }
    }

    /** Reject local or reserved IP literals without resolving ordinary DNS hostnames. */
    private static boolean isUnsafeAddressLiteral(String host) {
        String address = host;
        if (address.startsWith("[") && address.endsWith("]")) {
            address = address.substring(1, address.length() - 1);
        }

        boolean numericHost = true;
        boolean hasDigit = false;
        for (int i = 0; i < address.length(); i++) {
            char c = address.charAt(i);
            if (c >= '0' && c <= '9') {
                hasDigit = true;
            } else if (c != '.') {
                numericHost = false;
                break;
            }
        }
        numericHost &= hasDigit;
        boolean ipv6Literal = address.indexOf(':') >= 0;
        if (!numericHost && !ipv6Literal) return false;
        if (address.indexOf('%') >= 0) return true;

        try {
            InetAddress parsed = InetAddress.getByName(address);
            byte[] bytes = parsed.getAddress();
            if (parsed.isAnyLocalAddress() || parsed.isLoopbackAddress()
                    || parsed.isLinkLocalAddress() || parsed.isSiteLocalAddress()
                    || parsed.isMulticastAddress()) {
                return true;
            }
            if (bytes.length == 4) return isUnsafeIpv4(bytes);
            if (bytes.length != 16) return true;
            if ((bytes[0] & 0xfe) == 0xfc) return true; // IPv6 unique-local fc00::/7.
            if (isIpv4MappedOrCompatible(bytes)) {
                byte[] ipv4 = {bytes[12], bytes[13], bytes[14], bytes[15]};
                return isUnsafeIpv4(ipv4);
            }
            return false;
        } catch (UnknownHostException invalidLiteral) {
            return true;
        }
    }

    private static boolean isUnsafeIpv4(byte[] address) {
        int first = address[0] & 0xff;
        int second = address[1] & 0xff;
        return first == 0
                || first == 255 && second == 255 && (address[2] & 0xff) == 255
                        && (address[3] & 0xff) == 255
                || first == 100 && (second & 0xc0) == 64; // Carrier-grade NAT 100.64.0.0/10.
    }

    private static boolean isIpv4MappedOrCompatible(byte[] address) {
        for (int i = 0; i < 10; i++) {
            if (address[i] != 0) return false;
        }
        boolean mapped = (address[10] & 0xff) == 255 && (address[11] & 0xff) == 255;
        boolean compatible = address[10] == 0 && address[11] == 0;
        return mapped || compatible;
    }

    static String resolveHttpsRedirect(String baseUrl, String location) {
        String safeBase = normalizeHttpsUrl(baseUrl);
        if (safeBase == null || location == null || location.isEmpty()) return null;
        try {
            URI target = new URI(safeBase).resolve(new URI(location));
            return normalizeHttpsUrl(target.toString());
        } catch (Exception ignored) {
            return null;
        }
    }

    static boolean isSupportedContentType(String contentType) {
        if (contentType == null) return false;
        String mime = contentType.split(";", 2)[0].trim().toLowerCase(Locale.ROOT);
        return "image/png".equals(mime)
                || "image/jpeg".equals(mime)
                || "image/gif".equals(mime)
                || "image/webp".equals(mime);
    }

    static boolean isAllowedContentLength(long contentLength) {
        return contentLength != 0 && contentLength <= MAX_IMAGE_BYTES;
    }

    static int sampleSize(int width, int height) {
        if (width <= 0 || height <= 0) return 1;
        int sample = 1;
        while (Math.max(width / sample, height / sample) > MAX_DECODED_DIMENSION) {
            sample *= 2;
        }
        return sample;
    }
}
