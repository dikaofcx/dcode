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
            String protocol,
            String visionModel,
            MainActivity activity);

    public static native String nativePrompt(long sessionId, String prompt);

    public static native void nativeCloseSession(long sessionId);

    public static native String nativeResumeSession(long sessionId, String savedSessionId);

    public static native String nativeListSessions(String workspace);

    public static native String nativeStartServer(String workspace, int requestedPort, String password);

    public static native void nativeStopServer();

    public static native String nativeServerStatus();

    public static native String nativeServerLogs();

    public static native String nativeSetServerPassword(String password);

    public static native String nativeStartTunnel();

    public static native void nativeStopTunnel();

    public static native String nativeCreatePairingCode(String password);

    public static native String nativeCheckUpdate(int installedVersionCode, int apiLevel);

    public static native String nativeDownloadUpdate(String manifestJson, String cacheDir);
}
