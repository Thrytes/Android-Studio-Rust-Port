package dev.remu.probe;

import android.app.Activity;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.util.Log;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Disposable, permission-free input and storage fixture. */
public final class MainActivity extends Activity {
    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        if (getApplicationInfo().nativeLibraryDir != null) {
            try {
                String version = getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
                if (!version.startsWith("v")) {
                    try {
                        System.loadLibrary("probe");
                        Log.i("RemuProbe", "Loaded native " + version);
                    } catch (UnsatisfiedLinkError error) {
                        Log.e("RemuProbe", "Native load failed for " + version, error);
                    }
                }
            } catch (android.content.pm.PackageManager.NameNotFoundException e) {
                throw new AssertionError(e);
            }
        }
        SharedPreferences data = getSharedPreferences("probe", MODE_PRIVATE);
        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        layout.setPadding(56, 48, 56, 48);
        TextView title = new TextView(this);
        title.setTextSize(30);
        title.setText("REMU input test");
        EditText value = new EditText(this);
        value.setHint("Type a test message");
        value.setSingleLine(true);
        Button save = new Button(this);
        save.setText("Save message");
        TextView result = new TextView(this);
        result.setTextSize(22);
        result.setText("Stored message: " + data.getString("message", "(empty)"));
        save.setOnClickListener(v -> {
            String text = value.getText().toString();
            data.edit().putString("message", text).apply();
            result.setText("Stored message: " + text);
            Log.i("RemuProbe", "Saved " + text.length() + " characters");
        });
        layout.addView(title);
        layout.addView(value);
        layout.addView(save);
        layout.addView(result);
        setContentView(layout);
        Log.i("RemuProbe", "Opened, saved=" + data.contains("message"));
    }
}
