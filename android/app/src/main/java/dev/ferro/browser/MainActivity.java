package dev.ferro.browser;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Bundle;
import android.os.Debug;
import android.os.Handler;
import android.os.Looper;
import android.text.SpannableStringBuilder;
import android.text.Spanned;
import android.text.TextPaint;
import android.text.method.LinkMovementMethod;
import android.text.style.ClickableSpan;
import android.text.style.ForegroundColorSpan;
import android.text.style.QuoteSpan;
import android.text.style.RelativeSizeSpan;
import android.text.style.StyleSpan;
import android.text.style.TypefaceSpan;
import android.util.TypedValue;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.BaseAdapter;
import android.widget.EditText;
import android.widget.ListView;
import android.widget.TextView;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.UnsupportedEncodingException;
import java.net.HttpURLConnection;
import java.net.URL;
import java.net.URLEncoder;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Lite engine, single tab. Java fetches with the OS network stack, Rust parses, and a recycling
 * ListView keeps only the on-screen rows as views. This process never loads WebView: Full mode is
 * {@link FullActivity} in its own process, which ends when Full closes.
 */
public final class MainActivity extends Activity {
    private static final String HOME = "ferro://home";
    private static final String UA = "Mozilla/5.0 (Linux; Android 10; Mobile) FerroBrowser/0.1 Lite";
    private static final int MAX_BYTES = 2_500_000; // same per-page cap as the Windows Lite engine
    private static final int MAX_REDIRECTS = 6;
    private static final int MAX_BACK = 50;
    private static final int REQ_FULL = 1;
    private static final String RS = "\u001e", US = "\u001f";
    private static final int EX = Spanned.SPAN_EXCLUSIVE_EXCLUSIVE;

    private final ExecutorService io = Executors.newSingleThreadExecutor();
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ArrayDeque<String> back = new ArrayDeque<>();
    private final ArrayList<String[]> rows = new ArrayList<>();
    private final RowAdapter adapter = new RowAdapter();

    private Ui ui;
    private ListView list;
    private String current = HOME;
    private int generation; // bumped by every load so late results of older loads are dropped

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        ui = new Ui(this, "Lite", () -> startFull(current), this::navigate);
        list = new ListView(this);
        list.setDivider(null);
        list.setAdapter(adapter);
        ui.fill(list);
        if (state != null) { // recreated (config change) or restored after process death
            ArrayList<String> saved = state.getStringArrayList("back");
            if (saved != null) back.addAll(saved);
            open(state.getString("url", HOME));
            return;
        }
        open(HOME);
        Uri data = getIntent().getData();
        if (data != null) navigate(data.toString());
    }

    @Override
    protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        out.putString("url", current);
        out.putStringArrayList("back", new ArrayList<>(back));
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (intent.getData() != null) navigate(intent.getData().toString());
    }

    @Override
    protected void onDestroy() {
        main.removeCallbacksAndMessages(null); // pending UI work of this instance must not outlive it
        io.shutdownNow();
        super.onDestroy();
    }

    /** All callers run on the main thread, as does onDestroy, so the check cannot race the shutdown. */
    private void runIo(Runnable task) {
        if (!io.isShutdown()) io.execute(task);
    }

    private boolean alive() {
        return !isFinishing() && !isDestroyed();
    }

    @Override
    public void onBackPressed() {
        if (!back.isEmpty()) open(back.pop());
        else super.onBackPressed();
    }

    /** User navigation. Sites that need JavaScript go straight to Full; others record history. */
    private void navigate(String input) {
        String url = Native.normalize(input);
        if (Native.recommendsFull(url)) {
            startFull(url);
            return;
        }
        pushHistory(url);
        open(url);
    }

    private void pushHistory(String next) {
        if (next.equals(current)) return;
        back.push(current);
        while (back.size() > MAX_BACK) back.removeLast();
    }

    private void open(String url) {
        current = url;
        ui.showUrl(url);
        loadLite(url);
    }

    private void startFull(String url) {
        if (url.startsWith("ferro://")) {
            ui.status.setText("Open a web page first, then switch to Full");
            return;
        }
        startActivityForResult(new Intent(this, FullActivity.class).putExtra(FullActivity.EXTRA_URL, url), REQ_FULL);
    }

    /** Full returns the page it was on when the user switched back to Lite. */
    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        String url = request == REQ_FULL && data != null ? data.getStringExtra(FullActivity.EXTRA_URL) : null;
        if (url == null) return; // back from Full: this page is still on screen
        pushHistory(url);
        open(url); // no auto-route here, or a JavaScript site would bounce straight back to Full
    }

    private void loadLite(String url) {
        final int gen = ++generation;
        ui.status.setText("Lite · loading…");
        runIo(() -> {
            String page;
            if (url.startsWith("ferro://")) {
                page = Native.home();
            } else {
                try {
                    page = fetch(url);
                } catch (IOException | RuntimeException e) {
                    page = Native.errorPage(url, e.toString());
                }
            }
            String done = page;
            main.post(() -> {
                if (gen == generation && alive()) show(done);
            });
        });
    }

    /** Follows redirects by hand (HttpURLConnection will not cross http to https) and reads at most MAX_BYTES. */
    private static String fetch(String url) throws IOException {
        long start = System.nanoTime();
        String u = url;
        for (int i = 0; i <= MAX_REDIRECTS; i++) {
            HttpURLConnection c = (HttpURLConnection) new URL(u).openConnection();
            try {
                c.setInstanceFollowRedirects(false);
                c.setConnectTimeout(15_000);
                c.setReadTimeout(20_000);
                c.setRequestProperty("User-Agent", UA);
                c.setRequestProperty("Accept", "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5");
                int code = c.getResponseCode();
                String location = c.getHeaderField("Location");
                if (code >= 300 && code < 400 && location != null) {
                    u = new URL(new URL(u), location).toString();
                    continue;
                }
                String type = c.getContentType();
                InputStream in = code >= 400 ? c.getErrorStream() : c.getInputStream();
                byte[] body = in == null ? new byte[0] : readCapped(in);
                long ms = (System.nanoTime() - start) / 1_000_000;
                return Native.parse(u, body, type == null ? "" : type, code, ms);
            } finally {
                c.disconnect();
            }
        }
        throw new IOException("Too many redirects");
    }

    private static byte[] readCapped(InputStream in) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream(64 * 1024);
        byte[] buf = new byte[16 * 1024];
        try (InputStream s = in) {
            int n;
            while (out.size() < MAX_BYTES
                    && (n = s.read(buf, 0, Math.min(buf.length, MAX_BYTES - out.size()))) > 0) {
                out.write(buf, 0, n);
            }
        }
        return out.toByteArray();
    }

    private void show(String page) {
        String[] recs = page.split(RS, -1);
        String[] head = recs[0].split(US, -1); // T title url status load_ms bytes
        rows.clear();
        for (int i = 1; i < recs.length; i++) rows.add(recs[i].split(US, -1));
        adapter.notifyDataSetChanged();
        list.setSelection(0);
        if (!at(head, 2).isEmpty()) current = at(head, 2); // final URL after redirects
        ui.showUrl(current);
        setTitle(at(head, 1));
        String base = String.format(Locale.US, "Lite · %s ms · %.1f KB",
                at(head, 4), parseLong(at(head, 5)) / 1024.0);
        ui.status.setText(base);
        // Measured after the page is drawn, with the same total dumpsys meminfo reports
        // (including graphics), so the number is not flattered by measuring too early.
        final int gen = generation;
        main.postDelayed(() -> runIo(() -> {
            Debug.MemoryInfo mi = new Debug.MemoryInfo();
            Debug.getMemoryInfo(mi);
            int kb = mi.getTotalPss();
            main.post(() -> {
                if (gen == generation && alive()) {
                    ui.status.setText(String.format(Locale.US, "%s · app RAM %.1f MB (PSS)", base, kb / 1024.0));
                }
            });
        }), 800);
    }

    private final class RowAdapter extends BaseAdapter {
        @Override
        public int getCount() {
            return rows.size();
        }

        @Override
        public Object getItem(int i) {
            return rows.get(i);
        }

        @Override
        public long getItemId(int i) {
            return i;
        }

        @Override
        public View getView(int i, View convert, ViewGroup parent) {
            TextView tv = convert instanceof TextView ? (TextView) convert : newRow();
            bind(tv, rows.get(i));
            return tv;
        }
    }

    private TextView newRow() {
        TextView tv = new TextView(this);
        tv.setTextColor(Ui.TEXT);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        tv.setLineSpacing(0, 1.15f);
        tv.setMovementMethod(LinkMovementMethod.getInstance());
        return tv;
    }

    /** Rows are recycled, so every property a kind changes is reset here first. */
    private void bind(TextView tv, String[] f) {
        int h = ui.dp(16);
        tv.setPadding(h, ui.dp(6), h, ui.dp(6));
        tv.setBackgroundColor(Color.TRANSPARENT);
        tv.setOnClickListener(null);
        CharSequence text;
        switch (f[0]) {
            case "H":
                text = heading(f);
                tv.setPadding(h, ui.dp(14), h, ui.dp(4));
                break;
            case "L":
                text = spans(f, 1).insert(0, "•  ");
                break;
            case "Q":
                text = whole(spans(f, 1), new QuoteSpan(Ui.MUTED));
                break;
            case "C":
                text = whole(new SpannableStringBuilder(at(f, 1)), new TypefaceSpan("monospace"),
                        new ForegroundColorSpan(Ui.CODE), new RelativeSizeSpan(0.9f));
                tv.setBackgroundColor(Ui.CODE_BG);
                tv.setPadding(h, ui.dp(10), h, ui.dp(10));
                break;
            case "D":
                text = whole(new SpannableStringBuilder("──────────"), new ForegroundColorSpan(Ui.MUTED));
                break;
            case "S":
                text = whole(new SpannableStringBuilder("🔍  " + at(f, 3)), new ForegroundColorSpan(Ui.LINK));
                tv.setOnClickListener(v -> askSearch(at(f, 1), at(f, 2), at(f, 3)));
                break;
            case "B":
                text = whole(new SpannableStringBuilder("⚠  This page needs JavaScript or failed in Lite.\nTap to open it in Full mode."),
                        new ForegroundColorSpan(Ui.WARN));
                tv.setOnClickListener(v -> startFull(current));
                break;
            default: // "P" and any kind a newer core might add
                text = spans(f, 1);
        }
        tv.setText(text);
    }

    private SpannableStringBuilder heading(String[] f) {
        int level = (int) parseLong(at(f, 1));
        float size = level <= 1 ? 1.6f : level == 2 ? 1.35f : level == 3 ? 1.15f : 1.05f;
        return whole(spans(f, 2), new RelativeSizeSpan(size), new StyleSpan(Typeface.BOLD));
    }

    /** Span fields come in triples: flags, href, text. */
    private SpannableStringBuilder spans(String[] f, int from) {
        SpannableStringBuilder sb = new SpannableStringBuilder();
        for (int i = from; i + 2 < f.length; i += 3) {
            String flags = f[i], href = f[i + 1];
            int s = sb.length();
            sb.append(f[i + 2]);
            int e = sb.length();
            if (s == e) continue;
            if (flags.indexOf('b') >= 0) sb.setSpan(new StyleSpan(Typeface.BOLD), s, e, EX);
            if (flags.indexOf('i') >= 0) sb.setSpan(new StyleSpan(Typeface.ITALIC), s, e, EX);
            if (flags.indexOf('c') >= 0) {
                sb.setSpan(new TypefaceSpan("monospace"), s, e, EX);
                sb.setSpan(new ForegroundColorSpan(Ui.CODE), s, e, EX);
            }
            if (!href.isEmpty()) sb.setSpan(new LinkSpan(href), s, e, EX);
        }
        return sb;
    }

    private static SpannableStringBuilder whole(SpannableStringBuilder sb, Object... styles) {
        for (Object st : styles) sb.setSpan(st, 0, sb.length(), EX);
        return sb;
    }

    private final class LinkSpan extends ClickableSpan {
        private final String url;

        LinkSpan(String url) {
            this.url = url;
        }

        @Override
        public void onClick(View v) {
            navigate(url);
        }

        @Override
        public void updateDrawState(TextPaint ds) {
            ds.setColor(Ui.LINK);
            ds.setUnderlineText(false);
        }
    }

    private void askSearch(String action, String param, String hint) {
        EditText q = new EditText(this);
        q.setHint(hint);
        q.setSingleLine(true);
        q.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        AlertDialog d = new AlertDialog.Builder(this, android.R.style.Theme_Material_Dialog_Alert)
                .setPositiveButton("Search", (di, w) -> submitSearch(action, param, q.getText().toString()))
                .setNegativeButton("Cancel", null)
                .create();
        d.setView(q, ui.dp(20), ui.dp(12), ui.dp(20), 0);
        q.setOnEditorActionListener((v, id, ev) -> {
            d.dismiss();
            submitSearch(action, param, q.getText().toString());
            return true;
        });
        d.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE);
        d.show();
        q.requestFocus();
    }

    private void submitSearch(String action, String param, String query) {
        if (query.trim().isEmpty()) return;
        try {
            String sep = action.contains("?") ? "&" : "?";
            navigate(action + sep + param + "=" + URLEncoder.encode(query.trim(), "UTF-8"));
        } catch (UnsupportedEncodingException impossible) {
            throw new AssertionError(impossible); // UTF-8 is always supported
        }
    }

    private static String at(String[] f, int i) {
        return i < f.length ? f[i] : "";
    }

    private static long parseLong(String s) {
        try {
            return Long.parseLong(s);
        } catch (NumberFormatException e) {
            return 0;
        }
    }
}
