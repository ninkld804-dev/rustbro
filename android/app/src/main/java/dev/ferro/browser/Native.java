package dev.ferro.browser;

/** Rust Lite engine (android/rust → libferro_android.so). Page format is documented there. */
final class Native {
    static {
        System.loadLibrary("ferro_android");
    }

    private Native() {}

    /** Decodes, parses and flattens a fetched page into records for {@link MainActivity}. */
    static native String parse(String url, byte[] body, String contentType, int status, long elapsedMs);

    static native String home();

    static native String errorPage(String url, String error);

    /** Omnibox input to URL; words become a DuckDuckGo Lite search. */
    static native String normalize(String input);

    /** Omnibox input to URL for Full: words become a full DuckDuckGo search. */
    static native String normalizeFull(String input);

    /** Shared ad/tracker list, also used by the Windows shell. */
    static native boolean shouldBlock(String url);

    /** Sites that need JavaScript (YouTube etc.) open straight in Full mode. */
    static native boolean recommendsFull(String url);
}
