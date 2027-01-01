package com.example.ui;

import android.os.Bundle;
import androidx.appcompat.app.AppCompatActivity;

@Override
public class MainActivity extends AppCompatActivity {
    private final String title = "Welcome";
    private int count;

    public MainActivity() {}

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        count = 0;
    }

    public String title() {
        return title;
    }
}
