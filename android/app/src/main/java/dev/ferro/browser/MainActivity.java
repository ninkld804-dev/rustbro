package dev.ferro.browser;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Outline;
import android.view.ViewOutlineProvider;
import android.widget.LinearLayout;
import android.widget.FrameLayout;
import android.view.Gravity;
import android.text.TextUtils;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.InsetDrawable;
import android.text.Layout;
import android.text.style.AbsoluteSizeSpan;
import android.text.style.LeadingMarginSpan;
import android.util.LruCache;
import android.widget.AbsListView;
import android.widget.ImageView;
import java.util.HashSet;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Build;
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
    private static final int MAX_IMG_BYTES = 3_000_000;
    private static final int MAX_REDIRECTS = 6;
    private static final int MAX_BACK = 50;
    private static final int REQ_FULL = 1;
    private static final String RS = "\u001e", US = "\u001f";
    private static final int EX = Spanned.SPAN_EXCLUSIVE_EXCLUSIVE;

    private final ExecutorService io = Executors.newSingleThreadExecutor();
    private final ExecutorService imgPool = Executors.newFixedThreadPool(3);
    private final HashSet<String> failed = new HashSet<>();
    private final HashSet<String> inFlight = new HashSet<>();
    private final LruCache<String, Bitmap> cache = new LruCache<String, Bitmap>(
            (int) Math.min(8L * 1024 * 1024, Runtime.getRuntime().maxMemory() / 16)) {
        @Override
        protected int sizeOf(String k, Bitmap b) {
            return b.getByteCount();
        }
    };
    private int screenW;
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
        screenW = getResources().getDisplayMetrics().widthPixels;
        ui = new Ui(this, "Lite", () -> startFull(current), this::navigate);
        list = new ListView(this);
        list.setDivider(null);
        list.setBackgroundColor(Ui.PAGE_BG);
        list.setCacheColorHint(Ui.PAGE_BG);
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
        imgPool.shutdownNow();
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
        return readCapped(in, MAX_BYTES);
    }

    private static byte[] readCapped(InputStream in, int max) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream(64 * 1024);
        byte[] buf = new byte[16 * 1024];
        try (InputStream s = in) {
            int n;
            while (out.size() < max
                    && (n = s.read(buf, 0, Math.min(buf.length, max - out.size()))) > 0) {
                out.write(buf, 0, n);
            }
        }
        return out.toByteArray();
    }

    private void show(String page) {
        String[] recs = page.split(RS, -1);
        String[] head = recs[0].split(US, -1); // T title url status load_ms bytes
        cache.evictAll();
        failed.clear();
        inFlight.clear();
        rows.clear();
        boolean hasResults = false;
        for (int i = 1; i < recs.length; i++) {
            String[] r = recs[i].split(US, -1);
            if ("R".equals(r[0])) hasResults = true;
            rows.add(r);
        }
        String finalUrl = !at(head, 2).isEmpty() ? at(head, 2) : current;
        if (!hasResults && !finalUrl.startsWith("ferro://")) {
            rows.add(0, new String[] {"HDR", at(head, 1), finalUrl});
        }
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
            // Where the RAM goes (API 23+): on real phones the GPU buffers ("gfx") can dwarf the
            // page itself, which the emulator does not show.
            String parts = "";
            if (Build.VERSION.SDK_INT >= 23) {
                parts = String.format(Locale.US, " [gfx %s · java %s · native %s]",
                        mb(mi.getMemoryStat("summary.graphics")),
                        mb(mi.getMemoryStat("summary.java-heap")),
                        mb(mi.getMemoryStat("summary.native-heap")));
            }
            String extra = parts;
            main.post(() -> {
                if (gen == generation && alive()) {
                    ui.status.setText(String.format(Locale.US, "%s · app RAM %.1f MB (PSS)%s", base, kb / 1024.0, extra));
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
        public int getViewTypeCount() {
            return 3;
        }

        @Override
        public int getItemViewType(int i) {
            String k = rows.get(i)[0];
            return "I".equals(k) ? 1 : "R".equals(k) || "HDR".equals(k) ? 2 : 0;
        }

        @Override
        public View getView(int i, View convert, ViewGroup parent) {
            String[] f = rows.get(i);
            if (getItemViewType(i) == 1) {
                ImageView iv = convert instanceof ImageView ? (ImageView) convert : newImage();
                bindImage(iv, f);
                return iv;
            }
            if (getItemViewType(i) == 2) {
                View card = convert != null ? convert : newCard();
                bindCard(card, f);
                return card;
            }
            TextView tv = convert instanceof TextView ? (TextView) convert : newRow();
            bind(tv, f);
            return tv;
        }
    }

    private TextView newRow() {
        TextView tv = new TextView(this);
        tv.setMovementMethod(LinkMovementMethod.getInstance());
        return tv;
    }


    /** Holder for the result/header card: site icon, site name, url line, title, snippet. */
    private static final class Card {
        ImageView icon;
        TextView site, url, title, snippet;
    }

    private TextView cardText(int sp, int color) {
        TextView t = new TextView(this);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        t.setTextColor(color);
        return t;
    }

    private View newCard() {
        Card c = new Card();
        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        col.setBackgroundColor(Ui.PAGE_SURFACE);
        col.setPadding(ui.dp(16), ui.dp(16), ui.dp(16), ui.dp(16));
        LinearLayout head = new LinearLayout(this);
        head.setGravity(Gravity.CENTER_VERTICAL);
        c.icon = new ImageView(this);
        c.icon.setScaleType(ImageView.ScaleType.CENTER_CROP);
        c.icon.setOutlineProvider(new ViewOutlineProvider() {
            @Override
            public void getOutline(View v, Outline o) {
                o.setOval(0, 0, v.getWidth(), v.getHeight());
            }
        });
        c.icon.setClipToOutline(true);
        head.addView(c.icon, new LinearLayout.LayoutParams(ui.dp(32), ui.dp(32)));
        LinearLayout names = new LinearLayout(this);
        names.setOrientation(LinearLayout.VERTICAL);
        c.site = cardText(16, Ui.PAGE_TEXT);
        c.site.setSingleLine(true);
        c.site.setEllipsize(TextUtils.TruncateAt.END);
        c.url = cardText(14, Ui.PAGE_URL);
        c.url.setSingleLine(true);
        c.url.setEllipsize(TextUtils.TruncateAt.END);
        names.addView(c.site);
        names.addView(c.url);
        LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1);
        nlp.leftMargin = ui.dp(12);
        head.addView(names, nlp);
        col.addView(head);
        c.title = cardText(22, Ui.PAGE_LINK);
        c.title.setMaxLines(3);
        c.title.setEllipsize(TextUtils.TruncateAt.END);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tlp.topMargin = ui.dp(12);
        col.addView(c.title, tlp);
        c.snippet = cardText(15, Ui.PAGE_MUTED);
        c.snippet.setMaxLines(4);
        c.snippet.setEllipsize(TextUtils.TruncateAt.END);
        c.snippet.setLineSpacing(0, 1.25f);
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        slp.topMargin = ui.dp(8);
        col.addView(c.snippet, slp);
        FrameLayout wrap = new FrameLayout(this); // the page-coloured gap below each card
        wrap.setBackgroundColor(Ui.PAGE_BG);
        wrap.setPadding(0, 0, 0, ui.dp(8));
        wrap.addView(col, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        wrap.setTag(c);
        col.setTag(c);
        return wrap;
    }

    private static String hostOf(String url) {
        try {
            String h = Uri.parse(url).getHost();
            return h == null ? "" : h;
        } catch (RuntimeException e) {
            return "";
        }
    }

    /** scheme://host then the path segments joined with a chevron, like the Google app. */
    private static String prettyUrl(String url) {
        try {
            Uri u = Uri.parse(url);
            String host = u.getHost();
            if (host == null) return url;
            StringBuilder sb = new StringBuilder();
            sb.append(u.getScheme()).append("://").append(host);
            for (String seg : u.getPathSegments()) sb.append(" › ").append(seg);
            return sb.toString();
        } catch (RuntimeException e) {
            return url;
        }
    }

    private void bindCard(View wrap, String[] f) {
        Card c = (Card) wrap.getTag();
        boolean header = "HDR".equals(f[0]);
        String url = header ? at(f, 2) : at(f, 1);
        String host = hostOf(url);
        String site = header ? (host.startsWith("www.") ? host.substring(4) : host)
                : at(f, 3).isEmpty() ? host : at(f, 3);
        String title = header ? at(f, 1).isEmpty() ? site : at(f, 1)
                : at(f, 2).isEmpty() ? url : at(f, 2);
        String snippet = header ? "" : at(f, 4);
        c.site.setText(site);
        c.url.setText(prettyUrl(url));
        c.title.setText(title);
        c.title.setTextColor(header ? Ui.PAGE_TEXT : Ui.PAGE_LINK);
        c.snippet.setText(snippet);
        c.snippet.setVisibility(snippet.isEmpty() ? View.GONE : View.VISIBLE);
        bindIcon(c.icon, host, site);
        View col = ((ViewGroup) wrap).getChildAt(0);
        if (header) {
            col.setOnClickListener(null);
            col.setClickable(false);
        } else {
            col.setOnClickListener(v -> navigate(url));
        }
    }

    /** Circle with the site's first letter, shown until (or instead of) the real icon. */
    private final class LetterDrawable extends Drawable {
        private final String letter;
        private final Paint bg = new Paint(Paint.ANTI_ALIAS_FLAG), fg = new Paint(Paint.ANTI_ALIAS_FLAG);

        LetterDrawable(String site) {
            letter = site.isEmpty() ? "?" : site.substring(0, site.offsetByCodePoints(0, 1)).toUpperCase(Locale.ROOT);
            bg.setColor(Ui.PAGE_RULE);
            fg.setColor(Ui.PAGE_TEXT);
            fg.setTextAlign(Paint.Align.CENTER);
        }

        @Override
        public void draw(Canvas cv) {
            android.graphics.Rect r = getBounds();
            cv.drawCircle(r.exactCenterX(), r.exactCenterY(), Math.min(r.width(), r.height()) / 2f, bg);
            fg.setTextSize(r.height() * 0.5f);
            cv.drawText(letter, r.exactCenterX(), r.exactCenterY() - (fg.ascent() + fg.descent()) / 2f, fg);
        }

        @Override
        public void setAlpha(int a) {}

        @Override
        public void setColorFilter(android.graphics.ColorFilter cf) {}

        @Override
        public int getOpacity() {
            return PixelFormat.TRANSLUCENT;
        }
    }

    /** Same host loads once: the icon URL is the cache key. */
    private void bindIcon(ImageView iv, String host, String site) {
        if (host.isEmpty()) {
            iv.setTag(null);
            iv.setImageDrawable(new LetterDrawable(site));
            return;
        }
        String key = "https://icons.duckduckgo.com/ip3/" + host + ".ico";
        iv.setTag(key);
        Bitmap b = cache.get(key);
        if (b != null) {
            iv.setImageBitmap(b);
            return;
        }
        iv.setImageDrawable(new LetterDrawable(site));
        if (failed.contains(key) || !inFlight.add(key) || imgPool.isShutdown()) return;
        final int gen = generation;
        imgPool.execute(() -> {
            Bitmap bm = loadImage(key);
            main.post(() -> {
                inFlight.remove(key);
                if (gen != generation || !alive()) return;
                if (bm == null) failed.add(key);
                else {
                    cache.put(key, bm);
                    adapter.notifyDataSetChanged();
                }
            });
        });
    }

    private ImageView newImage() {
        ImageView iv = new ImageView(this);
        iv.setAdjustViewBounds(true);
        iv.setScaleType(ImageView.ScaleType.FIT_CENTER);
        iv.setPadding(ui.dp(16), ui.dp(6), ui.dp(16), ui.dp(6));
        return iv;
    }

    private GradientDrawable box(int fill, int stroke) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(fill);
        g.setCornerRadius(ui.dp(stroke == 0 ? 8 : 22));
        if (stroke != 0) g.setStroke(ui.dp(1), stroke);
        return g;
    }

    private void inset(TextView tv, Drawable d, int vInsetDp, int padH, int padV) {
        tv.setBackground(new InsetDrawable(d, ui.dp(16), ui.dp(vInsetDp), ui.dp(16), ui.dp(vInsetDp)));
        tv.setPadding(ui.dp(padH), ui.dp(padV), ui.dp(padH), ui.dp(padV));
    }

    /** Rows are recycled, so every property a kind changes is reset here first. */
    private static final java.util.regex.Pattern BARE_URL =
            java.util.regex.Pattern.compile("(https?://)?[\\w.-]+\\.[a-z]{2,}(/\\S*)?", java.util.regex.Pattern.CASE_INSENSITIVE);

    private void bind(TextView tv, String[] f) {
        int h = ui.dp(16);
        tv.setTextColor(Ui.PAGE_TEXT);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        tv.setTypeface(Typeface.DEFAULT);
        tv.setLineSpacing(0, 1.35f);
        tv.setPadding(h, ui.dp(5), h, ui.dp(5));
        tv.setBackground(null);
        tv.setMinHeight(0);
        tv.setMaxHeight(Integer.MAX_VALUE);
        tv.setOnClickListener(null);
        CharSequence text;
        switch (f[0]) {
            case "H": {
                int level = (int) parseLong(at(f, 1));
                int sp = level <= 1 ? 26 : level == 2 ? 22 : level == 3 ? 19 : 17;
                text = whole(spans(f, 2), new AbsoluteSizeSpan(sp, true), new StyleSpan(Typeface.BOLD));
                tv.setPadding(h, ui.dp(level <= 2 ? 22 : 16), h, ui.dp(6));
                break;
            }
            case "L": {
                SpannableStringBuilder sb = spans(f, 1).insert(0, "•  ");
                int w = (int) Layout.getDesiredWidth("•  ", tv.getPaint());
                sb.setSpan(new LeadingMarginSpan.Standard(ui.dp(4), ui.dp(4) + w), 0, sb.length(), Spanned.SPAN_PARAGRAPH | Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                text = sb;
                tv.setPadding(h, ui.dp(3), h, ui.dp(3));
                break;
            }
            case "Q":
                text = whole(spans(f, 1), new QuoteSpan(Ui.PAGE_RULE), new ForegroundColorSpan(Ui.PAGE_MUTED));
                break;
            case "C":
                text = new SpannableStringBuilder(at(f, 1));
                tv.setTypeface(Typeface.MONOSPACE);
                tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
                inset(tv, box(Ui.PAGE_CODE_BG, 0), 5, 28, 12);
                break;
            case "D":
                text = "";
                tv.setHeight(ui.dp(17));
                tv.setPadding(0, 0, 0, 0);
                tv.setBackground(new InsetDrawable(new ColorDrawable(Ui.PAGE_RULE), h, ui.dp(8), h, ui.dp(8)));
                break;
            case "S":
                text = "🔍  " + at(f, 3);
                tv.setTextColor(Ui.PAGE_MUTED);
                inset(tv, box(Ui.PAGE_SEARCH_BG, Ui.PAGE_SEARCH_BG), 6, 20, 12);
                tv.setOnClickListener(v -> askSearch(at(f, 1), at(f, 2), at(f, 3)));
                break;
            case "B":
                text = "⚠  This page needs JavaScript or failed in Lite.\nTap to open it in Full mode.";
                tv.setTextColor(Ui.PAGE_BANNER_TEXT);
                inset(tv, box(Ui.PAGE_BANNER_BG, 0), 8, 16, 14);
                tv.setOnClickListener(v -> startFull(current));
                break;
            default: // "P" and any kind a newer core might add
                text = spans(f, 1);
                // A paragraph that is only a bare address (search results print one under each
                // result) reads like the green URL line of a search page.
                if (f.length == 4 && at(f, 2).isEmpty() && BARE_URL.matcher(at(f, 3).trim()).matches()) {
                    tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
                    tv.setTextColor(Ui.PAGE_URL);
                    tv.setPadding(h, 0, h, ui.dp(8));
                }
        }
        tv.setText(text);
    }

    private static String mb(String kbStat) {
        try {
            return String.format(Locale.US, "%.0f", Long.parseLong(kbStat) / 1024.0);
        } catch (RuntimeException e) {
            return "?";
        }
    }

    private void bindImage(ImageView iv, String[] f) {
        String src = at(f, 1);
        iv.setTag(src);
        if (failed.contains(src)) {
            collapse(iv);
            return;
        }
        Bitmap b = cache.get(src);
        if (b != null) {
            showBitmap(iv, b);
            return;
        }
        iv.setImageDrawable(null);
        iv.setBackgroundColor(Ui.PAGE_CODE_BG);
        long w = parseLong(at(f, 3)), hh = parseLong(at(f, 4));
        int cw = Math.max(1, screenW - ui.dp(32));
        int height = w > 0 && hh > 0 ? (int) Math.max(ui.dp(24), Math.min(hh * cw / w, 4L * cw)) : ui.dp(120);
        iv.setLayoutParams(new AbsListView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, height));
        if (!inFlight.add(src)) return;
        final int gen = generation;
        if (imgPool.isShutdown()) return;
        imgPool.execute(() -> {
            Bitmap bm = loadImage(src);
            main.post(() -> {
                inFlight.remove(src);
                if (gen != generation || !alive()) return;
                if (bm == null || bm.getWidth() < 48) {
                    failed.add(src);
                } else {
                    cache.put(src, bm);
                }
                if (iv.getTag() == src || src.equals(iv.getTag())) {
                    if (bm == null || bm.getWidth() < 48) collapse(iv);
                    else showBitmap(iv, bm);
                } else {
                    adapter.notifyDataSetChanged();
                }
            });
        });
    }

    private void collapse(ImageView iv) {
        iv.setImageDrawable(null);
        iv.setBackground(null);
        iv.setLayoutParams(new AbsListView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0));
    }

    private void showBitmap(ImageView iv, Bitmap b) {
        iv.setBackground(null);
        iv.setImageBitmap(b);
        iv.setLayoutParams(new AbsListView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
    }

    /** Runs on the image pool. Returns null on any failure. */
    private Bitmap loadImage(String url) {
        try {
            String u = url;
            for (int i = 0; i <= 3; i++) {
                HttpURLConnection c = (HttpURLConnection) new URL(u).openConnection();
                try {
                    c.setInstanceFollowRedirects(false);
                    c.setConnectTimeout(10_000);
                    c.setReadTimeout(10_000);
                    c.setRequestProperty("User-Agent", UA);
                    c.setRequestProperty("Accept", "image/*,*/*;q=0.5");
                    int code = c.getResponseCode();
                    String loc = c.getHeaderField("Location");
                    if (code >= 300 && code < 400 && loc != null) {
                        u = new URL(new URL(u), loc).toString();
                        continue;
                    }
                    if (code >= 400) return null;
                    String type = c.getContentType();
                    if (type != null && !type.trim().toLowerCase(Locale.US).startsWith("image/")) return null;
                    InputStream in = c.getInputStream();
                    if (in == null) return null;
                    byte[] body = readCapped(in, MAX_IMG_BYTES);
                    BitmapFactory.Options o = new BitmapFactory.Options();
                    o.inJustDecodeBounds = true;
                    BitmapFactory.decodeByteArray(body, 0, body.length, o);
                    if (o.outWidth <= 0 || o.outHeight <= 0) return null;
                    int sample = 1;
                    while (o.outWidth / sample > screenW) sample <<= 1;
                    o.inJustDecodeBounds = false;
                    o.inSampleSize = sample;
                    boolean jpeg = type != null && type.toLowerCase(Locale.US).contains("image/jpeg");
                    o.inPreferredConfig = jpeg ? Bitmap.Config.RGB_565 : Bitmap.Config.ARGB_8888;
                    return BitmapFactory.decodeByteArray(body, 0, body.length, o);
                } finally {
                    c.disconnect();
                }
            }
        } catch (IOException | RuntimeException | OutOfMemoryError e) {
            // fall through: the row just collapses
        }
        return null;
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
                sb.setSpan(new ForegroundColorSpan(Ui.PAGE_CODE), s, e, EX);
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
            ds.setColor(Ui.PAGE_LINK);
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
