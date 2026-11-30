package com.dikaofcx.dcode;

public final class TranscriptSessionPolicyTest {
    public static void main(String[] args) {
        check(TranscriptSessionPolicy.nativeSessionChanged(41L, 0L),
                "replacing an active native session must clear the prior transcript");
        check(!TranscriptSessionPolicy.nativeSessionChanged(0L, 0L),
                "initializing without an existing session should not require a replacement reset");
        check(!TranscriptSessionPolicy.nativeSessionChanged(41L, 41L),
                "the same native session should retain its ongoing transcript");
        check(TranscriptSessionPolicy.resumeSucceeded("saved session loaded"),
                "a successful saved-session resume should replace the visible transcript");
        check(!TranscriptSessionPolicy.resumeSucceeded("Dcode error: session not found"),
                "a failed resume must not discard the currently visible transcript");
        check(!TranscriptSessionPolicy.resumeSucceeded(null),
                "a missing native resume result must not be treated as success");
        check(TranscriptSessionPolicy.resumeCallbackIsCurrent(41L, 3L, 41L, 3L),
                "a completion for the current session generation should be accepted");
        check(!TranscriptSessionPolicy.resumeCallbackIsCurrent(41L, 3L, 42L, 4L),
                "a delayed completion must not replace a newer native session transcript");
        check(!TranscriptSessionPolicy.resumeCallbackIsCurrent(41L, 3L, 41L, 4L),
                "a superseded resume must not replace a later saved-session selection");
        check(!TranscriptSessionPolicy.resumeCallbackIsCurrent(0L, 3L, 0L, 3L),
                "a completion without an active native session must be discarded");
        System.out.println("TranscriptSessionPolicy tests passed.");
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
}
