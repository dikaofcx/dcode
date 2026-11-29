package com.dikaofcx.dcode;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import android.speech.tts.Voice;

import java.util.Locale;
import java.util.Set;

/**
 * Explicit on-device speech bridge. Recognition is created only after an explicit call action,
 * and only through Android's on-device recognizer. TTS uses only an installed offline voice.
 */
public final class LocalVoiceChat implements AutoCloseable {
    public interface Listener {
        void onStatus(String status);
        void onTranscript(String text);
        void onSpeechCompleted();
    }

    private final Activity activity;
    private final Listener listener;
    private SpeechRecognizer recognizer;
    private TextToSpeech tts;
    private Voice offlineVoice;
    private boolean ttsReady;
    private boolean speaking;
    private boolean closed;
    private String pendingSpeech;

    public LocalVoiceChat(Activity activity, Listener listener) {
        this.activity = activity;
        this.listener = listener;
    }

    public static boolean isOfflineRecognitionAvailable(Context context) {
        return Build.VERSION.SDK_INT >= 31
                && SpeechRecognizer.isOnDeviceRecognitionAvailable(context);
    }

    /** Initializes only local TTS capability; it does not access the microphone. */
    public void prepare() {
        if (tts != null || closed) return;
        tts = new TextToSpeech(activity, status -> {
            if (closed || tts == null) return;
            if (status != TextToSpeech.SUCCESS) {
                ttsReady = true;
                listener.onStatus("Offline speech output could not be initialized. Replies will stay on screen.");
                completePendingWithoutAudio();
                return;
            }

            ttsReady = true;
            tts.setOnUtteranceProgressListener(new UtteranceProgressListener() {
                @Override public void onStart(String utteranceId) {
                    if (closed) return;
                    speaking = true;
                    listener.onStatus("Speaking with the installed offline voice. Microphone is off.");
                }

                @Override public void onDone(String utteranceId) {
                    finishSpeechTurn();
                }

                @Override public void onError(String utteranceId) {
                    if (closed) return;
                    listener.onStatus("Offline speech output failed. The reply remains available as text.");
                    finishSpeechTurn();
                }

                @Override public void onStop(String utteranceId, boolean interrupted) {
                    finishSpeechTurn();
                }
            });

            Set<Voice> voices = tts.getVoices();
            if (voices != null) {
                String preferredLanguage = Locale.getDefault().getLanguage();
                for (Voice candidate : voices) {
                    if (!candidate.isNetworkConnectionRequired()
                            && candidate.getLocale() != null
                            && candidate.getLocale().getLanguage().equalsIgnoreCase(preferredLanguage)) {
                        offlineVoice = candidate;
                        break;
                    }
                }
                if (offlineVoice == null) {
                    for (Voice candidate : voices) {
                        if (!candidate.isNetworkConnectionRequired()) {
                            offlineVoice = candidate;
                            break;
                        }
                    }
                }
            }

            if (offlineVoice != null) {
                tts.setVoice(offlineVoice);
                listener.onStatus("Offline voice output is ready.");
                if (pendingSpeech != null) {
                    String text = pendingSpeech;
                    pendingSpeech = null;
                    speak(text);
                }
            } else {
                listener.onStatus("No offline voice is installed. Replies will stay on screen; no network voice is used.");
                completePendingWithoutAudio();
            }
        });
    }

    /** Starts one explicit recognition turn using the device-local recognizer. */
    public void listenOnce() {
        if (closed) return;
        if (Build.VERSION.SDK_INT < 31) {
            listener.onStatus("On-device speech recognition requires Android 12 or later.");
            return;
        }
        if (!isOfflineRecognitionAvailable(activity)) {
            listener.onStatus("On-device speech recognition is unavailable on this device.");
            return;
        }

        stopRecognizer();
        try {
            recognizer = SpeechRecognizer.createOnDeviceSpeechRecognizer(activity);
            recognizer.setRecognitionListener(new RecognitionListener() {
                @Override public void onReadyForSpeech(Bundle params) {
                    if (!closed) listener.onStatus("Listening now · on-device · tap Mute to pause.");
                }
                @Override public void onBeginningOfSpeech() { }
                @Override public void onRmsChanged(float rmsdB) { }
                @Override public void onBufferReceived(byte[] buffer) { }
                @Override public void onEndOfSpeech() {
                    if (!closed) listener.onStatus("Finishing on-device transcription… Microphone is off.");
                }
                @Override public void onError(int error) {
                    releaseRecognizer(false);
                    if (!closed) {
                        listener.onStatus("Offline recognition paused (code " + error + "). Tap Listen again to retry; no online fallback was used.");
                    }
                }
                @Override public void onResults(Bundle results) {
                    String text = "";
                    if (results != null) {
                        java.util.ArrayList<String> choices = results.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
                        if (choices != null && !choices.isEmpty()) text = choices.get(0);
                    }
                    releaseRecognizer(false);
                    if (closed) return;
                    if (text.trim().isEmpty()) listener.onStatus("No speech was recognized. Tap Listen again to retry.");
                    else listener.onTranscript(text.trim());
                }
                @Override public void onPartialResults(Bundle partialResults) { }
                @Override public void onEvent(int eventType, Bundle params) { }
            });
            Intent request = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH);
            request.putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM);
            request.putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag());
            request.putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true);
            request.putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, false);
            recognizer.startListening(request);
            listener.onStatus("Starting on-device recognizer…");
        } catch (Throwable error) {
            stopRecognizer();
            listener.onStatus("Could not start the on-device recognizer: " + error.getMessage());
        }
    }

    public void speak(String text) {
        if (closed || text == null || text.trim().isEmpty()) return;
        if (!ttsReady) {
            pendingSpeech = text;
            listener.onStatus("Preparing offline voice…");
            return;
        }
        if (offlineVoice == null || tts == null) {
            listener.onStatus("No offline voice is installed. Reply is available as text only; no network voice is used.");
            listener.onSpeechCompleted();
            return;
        }

        String spoken = text.length() > 2400 ? text.substring(0, 2390) + "…" : text;
        int result = tts.speak(spoken, TextToSpeech.QUEUE_FLUSH, null, "dcode-reply");
        if (result == TextToSpeech.ERROR) {
            listener.onStatus("Offline speech output failed. The reply remains available as text.");
            listener.onSpeechCompleted();
        }
    }

    public boolean isSpeaking() {
        return speaking;
    }

    /** Stops and releases the current microphone turn without ending the call. */
    public void stopListening() {
        stopRecognizer();
    }

    private void finishSpeechTurn() {
        if (closed) return;
        speaking = false;
        listener.onSpeechCompleted();
    }

    private void completePendingWithoutAudio() {
        if (pendingSpeech == null) return;
        pendingSpeech = null;
        if (!closed) listener.onSpeechCompleted();
    }

    private void stopRecognizer() {
        releaseRecognizer(true);
    }

    private void releaseRecognizer(boolean cancel) {
        if (recognizer != null) {
            if (cancel) try { recognizer.cancel(); } catch (Throwable ignored) { }
            try { recognizer.destroy(); } catch (Throwable ignored) { }
            recognizer = null;
        }
    }

    @Override
    public void close() {
        if (closed) return;
        closed = true;
        stopRecognizer();
        if (tts != null) {
            try { tts.stop(); } catch (Throwable ignored) { }
            try { tts.shutdown(); } catch (Throwable ignored) { }
            tts = null;
        }
        pendingSpeech = null;
        ttsReady = false;
        speaking = false;
        offlineVoice = null;
    }
}
