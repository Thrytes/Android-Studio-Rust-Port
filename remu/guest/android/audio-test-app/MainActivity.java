package dev.remu.audioprobe;

import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.media.MediaRecorder;
import android.os.Bundle;
import android.util.Log;
import android.widget.TextView;

public class MainActivity extends Activity {
    private static final String TAG = "REMU_AUDIO";
    private static final int SAMPLE_RATE = 48000;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        TextView tv = new TextView(this);
        tv.setText("REMU Audio Probe");
        setContentView(tv);

        String mode = getIntent().getStringExtra("mode");
        if (mode == null) mode = "play";
        final String runMode = mode;

        new Thread(() -> {
            try {
                if ("record".equals(runMode)) {
                    runRecord(tv);
                } else {
                    runPlay(tv);
                }
            } catch (Throwable t) {
                Log.e(TAG, "ERROR: " + t, t);
            }
        }).start();
    }

    private void runPlay(TextView tv) {
        int ch = AudioFormat.CHANNEL_OUT_STEREO;
        int enc = AudioFormat.ENCODING_PCM_16BIT;
        int minBuf = AudioTrack.getMinBufferSize(SAMPLE_RATE, ch, enc);
        int bufBytes = Math.max(minBuf, SAMPLE_RATE * 4 / 10);

        AudioTrack track = new AudioTrack.Builder()
                .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                        .build())
                .setAudioFormat(new AudioFormat.Builder()
                        .setEncoding(enc)
                        .setSampleRate(SAMPLE_RATE)
                        .setChannelMask(ch)
                        .build())
                .setBufferSizeInBytes(bufBytes)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .build();

        AudioManager am = getSystemService(AudioManager.class);
        int maxVol = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
        am.setStreamVolume(AudioManager.STREAM_MUSIC, maxVol, 0);

        short[] pcm = new short[SAMPLE_RATE * 2 / 4]; // 0.25 s stereo chunk
        double freq = 440.0;
        int totalFrames = 0;
        track.play();
        for (int chunk = 0; chunk < 6; chunk++) {
            for (int i = 0; i < pcm.length / 2; i++) {
                int idx = totalFrames + i;
                short s = (short) (16000.0 * Math.sin(2.0 * Math.PI * freq * idx / SAMPLE_RATE));
                pcm[i * 2] = s;
                pcm[i * 2 + 1] = s;
            }
            int written = track.write(pcm, 0, pcm.length);
            if (written > 0) totalFrames += written / 2;
            if (chunk == 2) {
                track.pause();
                try { Thread.sleep(150); } catch (InterruptedException ignored) {}
                track.play();
            }
        }
        track.stop();
        track.release();
        String msg = "PLAY_DONE frames=" + totalFrames + " maxVol=" + maxVol;
        Log.i(TAG, msg);
        runOnUiThread(() -> tv.setText(msg));
    }

    private void runRecord(TextView tv) {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            Log.i(TAG, "RECORD_DENIED");
            runOnUiThread(() -> tv.setText("RECORD_DENIED"));
            return;
        }
        int ch = AudioFormat.CHANNEL_IN_STEREO;
        int enc = AudioFormat.ENCODING_PCM_16BIT;
        int minBuf = AudioRecord.getMinBufferSize(SAMPLE_RATE, ch, enc);
        AudioRecord rec = new AudioRecord(
                MediaRecorder.AudioSource.MIC,
                SAMPLE_RATE,
                ch,
                enc,
                Math.max(minBuf, SAMPLE_RATE * 4 / 5));

        if (rec.getState() != AudioRecord.STATE_INITIALIZED) {
            Log.e(TAG, "RECORD_INIT_FAILED");
            runOnUiThread(() -> tv.setText("RECORD_INIT_FAILED"));
            return;
        }

        short[] buf = new short[4096];
        int totalSamples = 0;
        int nonzero = 0;
        int mn = 0, mx = 0;
        double sumSq = 0.0;
        rec.startRecording();
        for (int i = 0; i < 24; i++) {
            int n = rec.read(buf, 0, buf.length);
            if (n > 0) {
                for (int j = 0; j < n; j++) {
                    int s = buf[j];
                    if (s != 0) nonzero++;
                    if (totalSamples == 0 && j == 0) { mn = s; mx = s; }
                    else { if (s < mn) mn = s; if (s > mx) mx = s; }
                    sumSq += (double) s * s;
                }
                totalSamples += n;
            }
        }
        rec.stop();
        rec.release();
        double rms = totalSamples > 0 ? Math.sqrt(sumSq / totalSamples) : 0.0;
        String msg = String.format(java.util.Locale.US,
                "RECORD_DONE frames=%d nonzero=%d min=%d max=%d rms=%.2f",
                totalSamples / 2, nonzero, mn, mx, rms);
        Log.i(TAG, msg);
        runOnUiThread(() -> tv.setText(msg));
    }
}
