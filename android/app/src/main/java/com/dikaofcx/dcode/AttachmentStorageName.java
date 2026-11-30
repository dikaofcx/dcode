package com.dikaofcx.dcode;

import java.util.concurrent.atomic.AtomicLong;

/** Generates safe, process-unique names for staged chat attachments. */
final class AttachmentStorageName {
    private static final AtomicLong NEXT_SEQUENCE = new AtomicLong();

    private AttachmentStorageName() {}

    static String create(long timestampMillis, String safeBase, String extension) {
        return timestampMillis + "_" + NEXT_SEQUENCE.incrementAndGet() + "_" + safeBase + "." + extension;
    }
}
