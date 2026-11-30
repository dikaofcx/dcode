package com.dikaofcx.dcode;

import java.util.concurrent.atomic.AtomicLong;

/** Tags asynchronous conversation work so resets can invalidate old callbacks. */
final class ConversationGeneration {
    private final AtomicLong value = new AtomicLong();

    long current() {
        return value.get();
    }

    long invalidate() {
        return value.incrementAndGet();
    }

    boolean isCurrent(long generation) {
        return value.get() == generation;
    }
}
