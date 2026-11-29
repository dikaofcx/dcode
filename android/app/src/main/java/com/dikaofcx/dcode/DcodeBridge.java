package com.dikaofcx.dcode;

public final class DcodeBridge {
    static {
        System.loadLibrary("dcode_android");
    }

    private DcodeBridge() {}

    public static native long nativeCreateSession(
            String workspace,
            String model,
            String baseUrl,
            String apiKey,
            MainActivity activity);

    public static native String nativePrompt(long sessionId, String prompt);

    public static native void nativeCloseSession(long sessionId);
}
