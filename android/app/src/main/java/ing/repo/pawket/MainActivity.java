package ing.repo.pawket;

import android.Manifest;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ProgressBar;
import android.widget.TextView;

/** The whole app: a box for a link, two buttons, and what was saved. */
public final class MainActivity extends Activity {
    private final Runnable listener = this::showSaves;
    private Saves saves;
    private EditText field;
    private TextView problem;

    @Override
    protected void onCreate(Bundle before) {
        super.onCreate(before);
        setContentView(R.layout.main);
        saves = ((App) getApplication()).saves;
        field = findViewById(R.id.link);
        problem = findViewById(R.id.problem);
        field.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence text, int start, int count, int after) {}

            @Override
            public void onTextChanged(CharSequence text, int start, int count, int after) {}

            @Override
            public void afterTextChanged(Editable text) {
                say(null);
                findViewById(R.id.choices).setVisibility(Links.find(text).isEmpty() ? View.GONE : View.VISIBLE);
            }
        });
        findViewById(R.id.paste).setOnClickListener(view -> paste());
        findViewById(R.id.video).setOnClickListener(view -> save(false));
        findViewById(R.id.song).setOnClickListener(view -> save(true));
        if (before == null) {
            take(getIntent());
        }
        saves.warmUp();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        take(intent);
    }

    @Override
    protected void onStart() {
        super.onStart();
        saves.listen(listener);
        showSaves();
    }

    @Override
    protected void onStop() {
        saves.unlisten(listener);
        super.onStop();
    }

    /** A link from another app's Share button. */
    private void take(Intent intent) {
        if (Intent.ACTION_SEND.equals(intent.getAction())) {
            fill(intent.getCharSequenceExtra(Intent.EXTRA_TEXT));
        }
    }

    private void paste() {
        ClipData copied = getSystemService(ClipboardManager.class).getPrimaryClip();
        fill(copied == null || copied.getItemCount() == 0 ? null : copied.getItemAt(0).coerceToText(this));
    }

    private void fill(CharSequence text) {
        String link = Links.find(text);
        field.setText(link);
        if (link.isEmpty()) {
            say("There’s no link there. Copy the link to a video or a song first.");
        } else {
            hideKeyboard();
        }
    }

    private void save(boolean song) {
        String link = Links.find(field.getText());
        if (Build.VERSION.SDK_INT >= 33) {
            // Only for the progress notice. Saving works without it.
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 0);
        }
        hideKeyboard();
        saves.add(link, song);
        field.setText("");
    }

    private void hideKeyboard() {
        field.clearFocus();
        getSystemService(InputMethodManager.class).hideSoftInputFromWindow(field.getWindowToken(), 0);
    }

    private void say(String words) {
        problem.setText(words);
        problem.setVisibility(words == null ? View.GONE : View.VISIBLE);
    }

    private void showSaves() {
        ViewGroup list = findViewById(R.id.saves);
        // The rows stay, so a screen reader keeps its place and only hears what changed.
        while (list.getChildCount() > saves.all().size()) {
            list.removeViewAt(list.getChildCount() - 1);
        }
        while (list.getChildCount() < saves.all().size()) {
            getLayoutInflater().inflate(R.layout.save, list);
        }
        for (int index = 0; index < list.getChildCount(); index++) {
            show(list.getChildAt(index), saves.all().get(index));
        }
    }

    private void show(View row, Save save) {
        set(row.findViewById(R.id.title), save.title);
        TextView state = row.findViewById(R.id.state);
        ProgressBar bar = row.findViewById(R.id.bar);
        Button act = row.findViewById(R.id.act);
        bar.setVisibility(save.isBusy() ? View.VISIBLE : View.GONE);
        bar.setIndeterminate(save.percent == 0);
        bar.setProgress(save.percent);
        state.setTextColor(getColor(save.state == Save.State.FAILED ? R.color.error : R.color.text2));
        switch (save.state) {
            case WAITING:
                set(state, "Waiting");
                set(act, "Cancel");
                act.setOnClickListener(view -> saves.stop(save));
                break;
            case FETCHING:
                set(state, "Saving");
                set(act, "Cancel");
                act.setOnClickListener(view -> saves.stop(save));
                break;
            case SAVED:
                boolean isSong = save.type.startsWith("audio/");
                set(state, isSong ? "Saved. It’s in your music apps." : "Saved. It’s in your gallery.");
                set(act, "Play");
                act.setOnClickListener(view -> play(save));
                break;
            default:
                set(state, save.problem);
                set(act, "Try again");
                act.setOnClickListener(view -> {
                    saves.remove(save);
                    saves.add(save.link, save.song);
                });
        }
    }

    private static void set(TextView view, String text) {
        if (!text.contentEquals(view.getText())) {
            view.setText(text);
        }
    }

    private void play(Save save) {
        Intent open = new Intent(Intent.ACTION_VIEW)
                .setDataAndType(save.file, save.type)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        try {
            startActivity(open);
        } catch (ActivityNotFoundException error) {
            say("This phone has no app that plays it.");
        }
    }
}
