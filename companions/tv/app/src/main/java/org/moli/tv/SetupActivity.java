package org.moli.tv;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import org.json.JSONObject;

/** Local, explicit setup. Installation does not change the selected screensaver. */
public final class SetupActivity extends Activity {
    private EditText configuration;
    private TextView status;
    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        LinearLayout form = new LinearLayout(this); form.setOrientation(LinearLayout.VERTICAL); form.setPadding(48,24,48,24);
        TextView heading = new TextView(this); heading.setText(R.string.setup_help); form.addView(heading);
        configuration = new EditText(this); configuration.setMinLines(6); configuration.setSingleLine(false);
        configuration.setText("{\"baseUrl\":\"http://moli.local:8790\"}");
        File file = new File(getFilesDir(), "config.json");
        try { if(file.isFile() && file.length() <= 8192) configuration.setText(new String(Files.readAllBytes(file.toPath()),StandardCharsets.UTF_8)); } catch(Exception ignored) { }
        form.addView(configuration);
        Button save = new Button(this); save.setText(R.string.save_config); form.addView(save);
        status = new TextView(this); form.addView(status);
        save.setOnClickListener(v -> {
            try {
                byte[] bytes = configuration.getText().toString().getBytes(StandardCharsets.UTF_8);
                if(bytes.length > 8192) throw new IllegalArgumentException();
                JSONObject parsed = new JSONObject(new String(bytes, StandardCharsets.UTF_8));
                new Config(parsed);
                File temporary = new File(getFilesDir(), "config.pending");
                Files.write(temporary.toPath(), bytes);
                Files.move(temporary.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING);
                status.setText(R.string.config_saved);
            } catch(Exception invalid) { status.setText(R.string.invalid_config); }
        });
        Button preview = new Button(this); preview.setText(R.string.preview); form.addView(preview);
        preview.setOnClickListener(v -> startActivity(new Intent(this, TvPreviewActivity.class)));
        Button demo = new Button(this); demo.setText(R.string.demo); form.addView(demo);
        demo.setOnClickListener(v -> startActivity(new Intent(this, TvPreviewActivity.class).putExtra("demo", true)));
        ScrollView scroll = new ScrollView(this); scroll.addView(form); setContentView(scroll);
    }
}
