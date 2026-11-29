package com.dikaofcx.dcode;

import java.util.Arrays;

public final class AttachmentPromptTest {
    public static void main(String[] args) {
        String enginePrompt = AttachmentPrompt.withImageMarkers(
                "Please describe this", Arrays.asList("photo_01.jpeg", "../private.png", "bad name.png"));
        check(enginePrompt.equals("Please describe this\n\n@attachments/photo_01.jpeg"),
                "only a safe internal image marker should be added to the engine prompt");
        check(AttachmentPrompt.forDisplay(enginePrompt).equals("Please describe this"),
                "image marker paths must be removed from user-facing text");
        check(AttachmentPrompt.withImageMarkers("", Arrays.asList("image.webp"))
                        .equals("@attachments/image.webp"),
                "image-only prompts should still include the internal marker");
        check(AttachmentPrompt.aspectHeightForWidth(180, 1200, 600, 300) == 90,
                "half-width image ratio should remain stable on a narrow viewport");
        check(AttachmentPrompt.aspectHeightForWidth(360, 1200, 600, 300) == 180,
                "height should scale with the available viewport width");
        check(AttachmentPrompt.aspectHeightForWidth(360, 600, 1800, 300) == 300,
                "tall images should respect the maximum height");
        check(AttachmentPrompt.aspectHeightForWidth(0, 100, 100, 300) == 0,
                "invalid dimensions should not produce a layout height");
        System.out.println("AttachmentPrompt tests passed.");
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
}
