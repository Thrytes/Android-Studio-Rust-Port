package com.example.variants;

import android.test.ActivityInstrumentationTestCase2;

/**
 * Temporary device probe (not committed): proves the instrumented test runner
 * on a real serial with the platform runner, no external test dependencies.
 */
public class MainActivityTest extends ActivityInstrumentationTestCase2<MainActivity> {
    public MainActivityTest() {
        super(MainActivity.class);
    }

    public void testActivityStarts() {
        String pkg = getActivity().getPackageName();
        if (!"com.example.variants.free".equals(pkg)) {
            throw new AssertionError("expected free flavor, got " + pkg);
        }
    }
}
