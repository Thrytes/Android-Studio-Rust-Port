package dev.remu.hwprobe;

import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.graphics.ImageFormat;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.media.Image;
import android.media.ImageReader;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;
import android.widget.TextView;
import java.io.FileOutputStream;
import java.nio.ByteBuffer;
import java.util.Collections;
import java.util.Locale;

public class MainActivity extends Activity {
    private static final String TAG = "REMU_HW";

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        TextView tv = new TextView(this);
        tv.setText("REMU HW Probe");
        setContentView(tv);

        String mode = getIntent().getStringExtra("mode");
        if (mode == null) mode = "sensors";
        if ("camera".equals(mode)) {
            runCamera(tv);
        } else {
            runSensors(tv);
        }
    }

    private void runSensors(TextView tv) {
        SensorManager sm = getSystemService(SensorManager.class);
        int[] types = { Sensor.TYPE_ACCELEROMETER, Sensor.TYPE_GYROSCOPE, Sensor.TYPE_MAGNETIC_FIELD };
        int[] counts = new int[3];
        long[] firstTs = new long[3];
        long[] lastTs = new long[3];
        String[] lastVal = new String[3];

        SensorEventListener listener = new SensorEventListener() {
            @Override
            public void onSensorChanged(SensorEvent e) {
                int idx = -1;
                if (e.sensor.getType() == Sensor.TYPE_ACCELEROMETER) idx = 0;
                else if (e.sensor.getType() == Sensor.TYPE_GYROSCOPE) idx = 1;
                else if (e.sensor.getType() == Sensor.TYPE_MAGNETIC_FIELD) idx = 2;
                if (idx < 0) return;
                if (counts[idx] == 0) firstTs[idx] = e.timestamp;
                lastTs[idx] = e.timestamp;
                counts[idx]++;
                lastVal[idx] = String.format(Locale.US, "%.3f,%.3f,%.3f",
                        e.values[0], e.values[1], e.values[2]);
            }
            @Override
            public void onAccuracyChanged(Sensor sensor, int accuracy) {}
        };

        for (int t : types) {
            Sensor s = sm.getDefaultSensor(t);
            if (s != null) {
                sm.registerListener(listener, s, SensorManager.SENSOR_DELAY_NORMAL);
            } else {
                Log.w(TAG, "SENSOR_MISSING type=" + t);
            }
        }

        new Handler(getMainLooper()).postDelayed(() -> {
            sm.unregisterListener(listener);
            String[] names = { "ACCEL", "GYRO", "MAG" };
            for (int i = 0; i < 3; i++) {
                long dt = counts[i] > 1 ? (lastTs[i] - firstTs[i]) : 0;
                Log.i(TAG, String.format(Locale.US,
                        "SENSOR name=%s count=%d dt_ns=%d last=%s",
                        names[i], counts[i], dt, lastVal[i] == null ? "none" : lastVal[i]));
            }
            Log.i(TAG, "SENSORS_DONE");
            tv.setText("SENSORS_DONE");
        }, 2500);
    }

    private void runCamera(TextView tv) {
        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            Log.i(TAG, "CAM_DENIED");
            tv.setText("CAM_DENIED");
            return;
        }
        try {
            CameraManager cm = getSystemService(CameraManager.class);
            String[] ids = cm.getCameraIdList();
            Log.i(TAG, "CAM_IDS count=" + ids.length);
            if (ids.length == 0) {
                Log.e(TAG, "CAM_NONE");
                return;
            }
            String camId = getIntent().getStringExtra("camId");
            if (camId == null) camId = ids[0];
            CameraCharacteristics cc = cm.getCameraCharacteristics(camId);
            Integer facing = cc.get(CameraCharacteristics.LENS_FACING);
            Log.i(TAG, "CAM_OPEN id=" + camId + " facing=" + facing);

            HandlerThread ht = new HandlerThread("cam");
            ht.start();
            Handler h = new Handler(ht.getLooper());
            ImageReader reader = ImageReader.newInstance(640, 480, ImageFormat.JPEG, 2);
            final String fid = camId;
            final boolean[] captured = { false };

            reader.setOnImageAvailableListener(r -> {
                if (captured[0]) return;
                try (Image img = r.acquireLatestImage()) {
                    if (img == null) return;
                    captured[0] = true;
                    ByteBuffer bb = img.getPlanes()[0].getBuffer();
                    byte[] data = new byte[bb.remaining()];
                    bb.get(data);
                    boolean soi = data.length >= 2 && (data[0] & 0xFF) == 0xFF && (data[1] & 0xFF) == 0xD8;
                    int nonzero = 0;
                    for (byte b : data) if (b != 0) nonzero++;
                    try (FileOutputStream fos = new FileOutputStream(getFilesDir() + "/cam_" + fid + ".jpg")) {
                        fos.write(data);
                    }
                    Log.i(TAG, String.format(Locale.US,
                            "CAM_DONE id=%s jpeg_bytes=%d soi=%s nonzero=%d",
                            fid, data.length, soi, nonzero));
                } catch (Throwable t) {
                    Log.e(TAG, "CAM_IMG_ERR: " + t, t);
                }
            }, h);

            cm.openCamera(camId, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice cam) {
                    try {
                        cam.createCaptureSession(Collections.singletonList(reader.getSurface()),
                                new CameraCaptureSession.StateCallback() {
                                    @Override
                                    public void onConfigured(CameraCaptureSession session) {
                                        try {
                                            CaptureRequest.Builder req =
                                                    cam.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE);
                                            req.addTarget(reader.getSurface());
                                            session.capture(req.build(), null, h);
                                            h.postDelayed(() -> {
                                                try { session.close(); } catch (Throwable ignored) {}
                                                try { cam.close(); } catch (Throwable ignored) {}
                                                try { reader.close(); } catch (Throwable ignored) {}
                                                ht.quitSafely();
                                                Log.i(TAG, "CAM_CLOSED id=" + fid);
                                            }, 1500);
                                        } catch (Throwable t) {
                                            Log.e(TAG, "CAM_CAP_ERR: " + t, t);
                                        }
                                    }
                                    @Override
                                    public void onConfigureFailed(CameraCaptureSession session) {
                                        Log.e(TAG, "CAM_CFG_FAILED");
                                    }
                                }, h);
                    } catch (Throwable t) {
                        Log.e(TAG, "CAM_SESS_ERR: " + t, t);
                    }
                }
                @Override
                public void onDisconnected(CameraDevice cam) { cam.close(); }
                @Override
                public void onError(CameraDevice cam, int err) {
                    Log.e(TAG, "CAM_ERR code=" + err);
                    cam.close();
                }
            }, h);
        } catch (Throwable t) {
            Log.e(TAG, "CAM_FATAL: " + t, t);
        }
    }
}
