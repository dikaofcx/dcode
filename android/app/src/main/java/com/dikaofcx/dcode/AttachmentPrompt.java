package com.dikaofcx.dcode;

import java.util.List;
import java.util.Locale;

/** Internal image prompt marker handling; never use marker paths in user-facing text. */
final class AttachmentPrompt {
    private AttachmentPrompt() {}

    static String withImageMarkers(String text, List<String> imageNames) {
        StringBuilder prompt = new StringBuilder(text == null ? "" : text.trim());
        if (imageNames == null) return prompt.toString();
        for (String name : imageNames) {
            if (!isSafeImageName(name)) continue;
            if (prompt.length() > 0) prompt.append("\n\n");
            prompt.append("@attachments/").append(name);
        }
        return prompt.toString();
    }

    static String forUserInput(String text) {
        return text == null ? "" : text.trim();
    }

    static String forDisplay(String text) {
        if (text == null || text.isEmpty()) return "";
        return text.replaceAll("(?<!\\S)@attachments/[A-Za-z0-9._-]+", " ").trim();
    }

    static int aspectHeightForWidth(int availableWidth, int imageWidth, int imageHeight, int maxHeight) {
        if (availableWidth <= 0 || imageWidth <= 0 || imageHeight <= 0 || maxHeight <= 0) return 0;
        long scaled = Math.round(availableWidth * (imageHeight / (double) imageWidth));
        return (int) Math.max(1L, Math.min((long) maxHeight, scaled));
    }

    private static boolean isSafeImageName(String name) {
        if (name == null || name.isEmpty() || !name.matches("[A-Za-z0-9._-]+")) return false;
        String lower = name.toLowerCase(Locale.ROOT);
        return lower.endsWith(".png") || lower.endsWith(".jpg") || lower.endsWith(".jpeg")
                || lower.endsWith(".gif") || lower.endsWith(".webp");
    }
}
