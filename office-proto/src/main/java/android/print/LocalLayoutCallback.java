package android.print;

/**
 * The SDK hides the constructors of the print callbacks, but a subclass in the
 * same package may call them. This lets the app drive a WebView's print adapter
 * directly and write the PDF into a file it owns.
 */
public class LocalLayoutCallback extends PrintDocumentAdapter.LayoutResultCallback {
    public interface Listener {
        void onFinished(PrintDocumentInfo info, boolean changed);
        void onFailed(CharSequence error);
    }

    private final Listener listener;

    public LocalLayoutCallback(Listener listener) {
        this.listener = listener;
    }

    @Override
    public void onLayoutFinished(PrintDocumentInfo info, boolean changed) {
        listener.onFinished(info, changed);
    }

    @Override
    public void onLayoutFailed(CharSequence error) {
        listener.onFailed(error);
    }
}
