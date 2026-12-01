package com.dikaofcx.dcode;

import java.net.InetAddress;
import java.net.URI;
import java.net.UnknownHostException;
import java.util.Locale;

/** Network and decode limits for user-requested remote Markdown image previews. */
final class MarkdownImagePolicy {
    static final int MAX_IMAGE_BYTES = 4_000_000;
    static final int MAX_DECODED_DIMENSION = 1_400;
    static final int MAX_DNS_ADDRESSES = 16;

    interface AddressResolver {
        InetAddress[] resolve(String host) throws UnknownHostException;
    }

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
            if (normalizedHost.endsWith(".")
                    || "localhost".equals(normalizedHost)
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

    /** Resolve once, reject the whole hostname if any answer is non-public, and return pins. */
    static InetAddress[] resolvePublicAddresses(String host) {
        return resolvePublicAddresses(host, InetAddress::getAllByName);
    }

    static InetAddress[] resolvePublicAddresses(String host, AddressResolver resolver) {
        if (host == null || host.isEmpty() || resolver == null) return null;
        String lookupHost = host;
        if (lookupHost.startsWith("[") && lookupHost.endsWith("]")) {
            lookupHost = lookupHost.substring(1, lookupHost.length() - 1);
        }
        try {
            InetAddress[] addresses = resolver.resolve(lookupHost);
            if (addresses == null || addresses.length == 0
                    || addresses.length > MAX_DNS_ADDRESSES) {
                return null;
            }
            InetAddress[] pinned = addresses.clone();
            for (InetAddress address : pinned) {
                if (address == null || !isPublicAddress(address)) return null;
            }
            return pinned;
        } catch (UnknownHostException | RuntimeException ignored) {
            return null;
        }
    }

    /** Only globally routable unicast IPv4 and IPv6 addresses are accepted for network pins. */
    static boolean isPublicAddress(InetAddress address) {
        if (address == null || address.isAnyLocalAddress() || address.isLoopbackAddress()
                || address.isLinkLocalAddress() || address.isSiteLocalAddress()
                || address.isMulticastAddress()) {
            return false;
        }
        byte[] bytes = address.getAddress();
        if (bytes.length == 4) return !isUnsafeIpv4(bytes);
        if (bytes.length != 16) return false;

        // Accept only IPv6 global-unicast space (2000::/3), then deny special-use subranges.
        if ((bytes[0] & 0xe0) != 0x20) return false;
        int secondHextet = ((bytes[2] & 0xff) << 8) | (bytes[3] & 0xff);
        if (bytes[0] == 0x20 && bytes[1] == 0x01
                && (secondHextet <= 0x01ff || secondHextet == 0x0db8)) {
            return false; // IETF protocol assignments and documentation prefix.
        }
        if (bytes[0] == 0x20 && bytes[1] == 0x02) return false; // 6to4 embeds IPv4.
        if (bytes[0] == 0x3f && (bytes[1] & 0xff) == 0xff
                && (bytes[2] & 0xf0) == 0) {
            return false; // 3fff::/20 documentation prefix.
        }
        return true;
    }

    /** Reject local or special-use IP literals without resolving ordinary DNS hostnames. */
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
            return !isPublicAddress(InetAddress.getByName(address));
        } catch (UnknownHostException invalidLiteral) {
            return true;
        }
    }

    private static boolean isUnsafeIpv4(byte[] address) {
        int first = address[0] & 0xff;
        int second = address[1] & 0xff;
        int third = address[2] & 0xff;
        return first == 0
                || first == 10
                || first == 100 && (second & 0xc0) == 64 // Carrier-grade NAT 100.64.0.0/10.
                || first == 127
                || first == 169 && second == 254
                || first == 172 && second >= 16 && second <= 31
                || first == 192 && (second == 0 && (third == 0 || third == 2)
                        || second == 88 && third == 99
                        || second == 168)
                || first == 198 && (second == 18 || second == 19
                        || second == 51 && third == 100)
                || first == 203 && second == 0 && third == 113
                || first >= 224;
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
        return contentLength == -1
                || contentLength > 0 && contentLength <= MAX_IMAGE_BYTES;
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
