package dev.ferro.browser;

import android.app.Activity;
import android.graphics.drawable.GradientDrawable;
import android.text.InputType;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Window chrome shared by the Lite and Full activities: omnibox, engine button, content, status. */
final class Ui {
    static final int BG = 0xFF202124, SURFACE = 0xFF303134, CODE_BG = 0xFF292A2D,
            TEXT = 0xFFE8EAED, MUTED = 0xFF9AA0A6, LINK = 0xFF8AB4F8, CODE = 0xFF81C995,
            WARN = 0xFFFDD663;
    // Google-dark page content: PAGE_BG shows between cards, PAGE_SURFACE is the card colour.
    static final int PAGE_BG = 0xFF131314, PAGE_SURFACE = 0xFF1F1F1F, PAGE_TEXT = 0xFFE3E3E3,
            PAGE_LINK = 0xFF8AB4F8, PAGE_MUTED = 0xFFBDC1C6, PAGE_RULE = 0xFF3C4043,
            PAGE_CODE_BG = 0xFF2D2E30, PAGE_CODE = 0xFF81C995, PAGE_BANNER_BG = 0xFF3C3A2E,
            PAGE_BANNER_TEXT = 0xFFFDE293, PAGE_SEARCH_BG = 0xFF303134, PAGE_URL = 0xFFBDC1C6;

    interface Go {
        void go(String input);
    }

    final EditText omnibox;
    final Button engine;
    final FrameLayout content;
    final TextView status;
    private final Activity activity;

    Ui(Activity a, String engineLabel, Runnable onEngine, Go onGo) {
        activity = a;
        a.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);

        LinearLayout root = new LinearLayout(a);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(BG);
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            // Android 15+ draws edge to edge: keep the UI clear of system bars and the keyboard.
            v.setPadding(insets.getSystemWindowInsetLeft(), insets.getSystemWindowInsetTop(),
                    insets.getSystemWindowInsetRight(), insets.getSystemWindowInsetBottom());
            return insets.consumeSystemWindowInsets();
        });

        LinearLayout bar = new LinearLayout(a);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(8), dp(6), dp(8), dp(6));
        omnibox = new EditText(a);
        omnibox.setSingleLine(true);
        omnibox.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        omnibox.setImeOptions(EditorInfo.IME_ACTION_GO);
        omnibox.setSelectAllOnFocus(true);
        omnibox.setHint("Search or type URL");
        omnibox.setTextColor(TEXT);
        omnibox.setHintTextColor(MUTED);
        omnibox.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        omnibox.setBackground(pill(SURFACE));
        omnibox.setPadding(dp(16), dp(10), dp(16), dp(10));
        omnibox.setOnEditorActionListener((v, id, ev) -> {
            hideKeyboard();
            onGo.go(omnibox.getText().toString());
            return true;
        });
        bar.addView(omnibox, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        engine = new Button(a);
        engine.setText(engineLabel);
        engine.setAllCaps(false);
        engine.setTextColor(LINK);
        engine.setBackground(pill(SURFACE));
        engine.setMinWidth(0);
        engine.setMinimumWidth(0);
        engine.setPadding(dp(16), 0, dp(16), 0);
        engine.setOnClickListener(v -> onEngine.run());
        LinearLayout.LayoutParams engineLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, dp(42));
        engineLp.leftMargin = dp(8);
        bar.addView(engine, engineLp);
        root.addView(bar);

        content = new FrameLayout(a);
        root.addView(content, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));

        status = new TextView(a);
        status.setTextColor(MUTED);
        status.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
        status.setSingleLine(true);
        status.setPadding(dp(14), dp(4), dp(14), dp(4));
        root.addView(status);

        a.setContentView(root);
    }

    /** Shows a URL in the omnibox; Ferro's own pages show an empty box with the hint. */
    void showUrl(String url) {
        omnibox.setText(url.startsWith("ferro://") ? "" : url);
    }

    void fill(android.view.View v) {
        content.addView(v, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
    }

    private void hideKeyboard() {
        InputMethodManager imm = (InputMethodManager) activity.getSystemService(Activity.INPUT_METHOD_SERVICE);
        if (imm != null) imm.hideSoftInputFromWindow(omnibox.getWindowToken(), 0);
        omnibox.clearFocus();
    }

    private GradientDrawable pill(int color) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(color);
        g.setCornerRadius(dp(22));
        return g;
    }

    int dp(int v) {
        return Math.round(v * activity.getResources().getDisplayMetrics().density);
    }
}
