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
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;

/** The whole app, one step at a time: a link, video or song, and the file. */
public final class MainActivity extends Activity {
    enum Step { PASTE, CHOOSE, GETTING, SAVED, TROUBLE }

    private static final String LINK = "link";
    private static final int EARLIER = 20;

    private final Runnable listener = this::show;
    private Saves saves;
    private EditText field;
    /** What was pasted or shared, until it is clear what to save of it. */
    private String link = "";
    private Step shown;
    private int saidQuarter;

    @Override
    protected void onCreate(Bundle before) {
        super.onCreate(before);
        setContentView(R.layout.main);
        saves = ((App) getApplication()).saves;
        field = findViewById(R.id.link);
        field.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence text, int start, int count, int after) {}

            @Override
            public void onTextChanged(CharSequence text, int start, int before, int count) {
                complain(0);
                // More than a letter at once is a paste, and needs no other button.
                if (count - before > 1 && !Links.find(text).isEmpty()) {
                    field.post(() -> take(field.getText()));
                }
            }

            @Override
            public void afterTextChanged(Editable text) {}
        });
        field.setOnEditorActionListener((view, action, key) -> {
            take(field.getText());
            return true;
        });
        findViewById(R.id.video).setOnClickListener(view -> save(false));
        findViewById(R.id.song).setOnClickListener(view -> save(true));
        findViewById(R.id.go).setOnClickListener(view -> go());
        findViewById(R.id.back).setOnClickListener(view -> startOver());
        if (before == null) {
            shared(getIntent());
        } else {
            link = before.getString(LINK, "");
        }
        saves.warmUp();
    }

    @Override
    protected void onSaveInstanceState(Bundle after) {
        super.onSaveInstanceState(after);
        after.putString(LINK, link);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        shared(intent);
    }

    @Override
    protected void onStart() {
        super.onStart();
        saves.listen(listener);
        show();
    }

    @Override
    protected void onStop() {
        saves.unlisten(listener);
        super.onStop();
    }

    @Override
    public void onBackPressed() {
        if (step() == Step.PASTE || step() == Step.GETTING) {
            super.onBackPressed();
        } else {
            startOver();
        }
    }

    // ---- what the person does

    /** A link from another app's Share button. */
    private void shared(Intent intent) {
        if (Intent.ACTION_SEND.equals(intent.getAction())) {
            take(intent.getCharSequenceExtra(Intent.EXTRA_TEXT));
        }
    }

    private void take(CharSequence text) {
        link = Links.find(text);
        field.setText("");
        if (link.isEmpty()) {
            saves.shown = null;
        }
        show();
        complain(link.isEmpty() ? R.string.not_a_link : 0);
    }

    private void paste() {
        ClipData copied = getSystemService(ClipboardManager.class).getPrimaryClip();
        take(copied == null || copied.getItemCount() == 0 ? null : copied.getItemAt(0).coerceToText(this));
    }

    private void save(boolean song) {
        if (link.isEmpty()) {
            return;
        }
        if (Build.VERSION.SDK_INT >= 33) {
            // Only for the progress notice. Saving works without it.
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 0);
        }
        String wanted = link;
        link = "";
        saves.add(wanted, song);
    }

    /** The one bright button. */
    private void go() {
        switch (step()) {
            case PASTE:
                paste();
                break;
            case SAVED:
                play(saves.shown);
                break;
            case TROUBLE:
                saves.again(saves.shown);
                break;
            default:
        }
    }

    private void startOver() {
        Step from = step();
        link = "";
        if (from == Step.GETTING) {
            saves.stop(saves.shown);
        } else if (from == Step.TROUBLE) {
            saves.remove(saves.shown);
        } else if (saves.shown != null && !saves.shown.isBusy()) {
            // An earlier one that is done must not come back.
            saves.shown = null;
        }
        show();
    }

    private void play(Save save) {
        Intent open = new Intent(Intent.ACTION_VIEW)
                .setDataAndType(save.file, save.type)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        try {
            startActivity(open);
        } catch (ActivityNotFoundException error) {
            complain(R.string.no_player);
        }
    }

    // ---- what the person sees

    Step step() {
        if (!link.isEmpty()) {
            return Step.CHOOSE;
        }
        if (saves.shown == null) {
            return Step.PASTE;
        }
        switch (saves.shown.state) {
            case SAVED:
                return Step.SAVED;
            case FAILED:
                return Step.TROUBLE;
            default:
                return Step.GETTING;
        }
    }

    private void show() {
        Step step = step();
        boolean isNew = step != shown;
        boolean isFirst = shown == null;
        shown = step;
        if (isNew) {
            complain(0);
            hideKeyboard();
        }
        Save save = saves.shown;
        int count = 3;
        int level = 0;
        int go = 0;
        int back = 0;
        switch (step) {
            case PASTE:
                count = 1;
                say(R.string.paste_title, "", "", getString(R.string.paste_help));
                go = R.string.paste;
                break;
            case CHOOSE:
                count = 2;
                say(R.string.choose_title, Save.nameOf(link), "", "");
                back = R.string.other_link;
                break;
            case GETTING:
                level = save.percent;
                say(R.string.getting_title, save.title, progress(save), getString(R.string.getting_help));
                back = R.string.cancel;
                break;
            case SAVED:
                level = 100;
                say(R.string.saved_title, save.title, "", getString(save.isSong() ? R.string.in_music : R.string.in_gallery));
                go = R.string.play;
                back = R.string.something_else;
                break;
            case TROUBLE:
                count = 0;
                say(R.string.trouble_title, save.title, "", getString(save.problem));
                go = R.string.try_again;
                back = R.string.other_link;
        }
        TextView header = findViewById(R.id.count);
        set(header, count == 0 ? "" : step == Step.SAVED ? getString(R.string.done) : getString(R.string.step, count));
        ((ProgressBar) findViewById(R.id.steps)).setProgress(count);
        ImageView cat = findViewById(R.id.cat);
        // The cat itself starts a little above the bottom of its picture and ends below the top.
        cat.setImageLevel(level == 0 ? 0 : level == 100 ? 10_000 : 900 + level * 76);
        cat.setRotation(step == Step.TROUBLE ? -12 : 0);
        see(R.id.link, step == Step.PASTE);
        see(R.id.video, step == Step.CHOOSE);
        see(R.id.song, step == Step.CHOOSE);
        label(R.id.go, go);
        label(R.id.back, back);
        showEarlier(step == Step.PASTE);
        if (isNew && !isFirst) {
            ((ScrollView) findViewById(R.id.page)).scrollTo(0, 0);
            findViewById(R.id.title).performAccessibilityAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS, null);
        }
        sayQuarter(step == Step.GETTING ? save.percent / 25 : 0);
    }

    private String progress(Save save) {
        if (save.state == Save.State.WAITING && saves.current() != save) {
            return getString(R.string.waiting);
        }
        if (save.percent == 0) {
            return getString(R.string.starting);
        }
        return save.percent >= 100 ? getString(R.string.almost) : getString(R.string.percent, save.percent);
    }

    /** How far it is, for the ears: now and then, not at every percent. */
    private void sayQuarter(int quarter) {
        if (quarter != saidQuarter && quarter > 0) {
            findViewById(R.id.page).announceForAccessibility(((TextView) findViewById(R.id.progress)).getText());
        }
        saidQuarter = quarter;
    }

    private void say(int title, String subject, String progress, String help) {
        set(findViewById(R.id.title), getString(title));
        set(findViewById(R.id.subject), subject);
        set(findViewById(R.id.progress), progress);
        set(findViewById(R.id.help), help);
    }

    private void complain(int words) {
        set(findViewById(R.id.problem), words == 0 ? "" : getString(words));
    }

    private void label(int id, int words) {
        set(findViewById(id), words == 0 ? "" : getString(words));
    }

    private void see(int id, boolean isSeen) {
        findViewById(id).setVisibility(isSeen ? View.VISIBLE : View.GONE);
    }

    private static void set(TextView view, String text) {
        if (!text.contentEquals(view.getText())) {
            view.setText(text);
        }
        view.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
    }

    private void showEarlier(boolean isSeen) {
        List<Save> earlier = new ArrayList<>();
        for (Save save : saves.all()) {
            if (isSeen && !save.isBusy() && earlier.size() < EARLIER) {
                earlier.add(save);
            }
        }
        ViewGroup list = findViewById(R.id.saves);
        // The rows stay, so a screen reader keeps its place and only hears what changed.
        while (list.getChildCount() > earlier.size()) {
            list.removeViewAt(list.getChildCount() - 1);
        }
        while (list.getChildCount() < earlier.size()) {
            getLayoutInflater().inflate(R.layout.save, list);
        }
        for (int index = 0; index < earlier.size(); index++) {
            Save save = earlier.get(index);
            View row = list.getChildAt(index);
            boolean isSaved = save.state == Save.State.SAVED;
            String words = getString(isSaved ? R.string.play : R.string.try_again);
            Button act = row.findViewById(R.id.act);
            set(row.findViewById(R.id.name), save.title);
            set(act, words);
            act.setContentDescription(words + ": " + save.title);
            act.setOnClickListener(view -> {
                if (isSaved) {
                    play(save);
                } else {
                    saves.again(save);
                }
            });
        }
        see(R.id.earlier, !earlier.isEmpty());
    }

    private void hideKeyboard() {
        field.clearFocus();
        getSystemService(InputMethodManager.class).hideSoftInputFromWindow(field.getWindowToken(), 0);
    }
}
