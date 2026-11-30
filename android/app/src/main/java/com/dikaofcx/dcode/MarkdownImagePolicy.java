package com.dikaofcx.dcode;

import java.net.URI;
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
                    || normalizedHost.endsWith(".local")) {
                return null;
            }
            return uri.normalize().toASCIIString();
        } catch (Exception ignored) {
            return null;
        }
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
