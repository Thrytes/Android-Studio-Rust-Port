package dev.rstudio.fixture;

import android.app.Activity;
import android.os.Bundle;
import android.widget.TextView;

/** Minimal launcher activity: shows the flavor-specific label, no dependencies. */
public class MainActivity extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        TextView view = new TextView(this);
        // Deliberately a separate string from the app label, so editing
        // res/values/strings.xml has a visible effect on the device.
        view.setText(getString(R.string.greeting));
        view.setTextSize(28f);
        view.setPadding(64, 200, 64, 64);
        setContentView(view);
    }
}
