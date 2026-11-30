package com.dikaofcx.dcode;

/** Decisions for keeping the visible transcript aligned with the active native session. */
final class TranscriptSessionPolicy {
    private TranscriptSessionPolicy() {}

    static boolean nativeSessionChanged(long previousSessionId, long nextSessionId) {
        return previousSessionId != nextSessionId;
    }

    static boolean resumeSucceeded(String result) {
        return result != null && !result.startsWith("Dcode error:");
    }

    static boolean resumeCallbackIsCurrent(long expectedSessionId, long expectedGeneration,
                                           long currentSessionId, long currentGeneration) {
        return expectedSessionId != 0
                && expectedSessionId == currentSessionId
                && expectedGeneration == currentGeneration;
    }
}
