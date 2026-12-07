package com.example.mobile;

import android.app.Activity;
import android.os.Bundle;
import android.util.Log;
import android.widget.TextView;

public class MainActivity extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Log.i("RustStudio", "modules-fixture flavor=" + BuildConfig.FLAVOR
                + " appId=" + BuildConfig.APPLICATION_ID);
        TextView view = new TextView(this);
        view.setText("Rust Studio fixture: " + BuildConfig.FLAVOR);
        setContentView(view);
    }
}
