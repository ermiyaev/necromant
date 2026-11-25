package android.print;

/** The write half of the pair; see LocalLayoutCallback. */
public class LocalWriteCallback extends PrintDocumentAdapter.WriteResultCallback {
    public interface Listener {
        void onFinished(PageRange[] pages);
        void onFailed(CharSequence error);
    }

    private final Listener listener;

    public LocalWriteCallback(Listener listener) {
        this.listener = listener;
    }

    @Override
    public void onWriteFinished(PageRange[] pages) {
        listener.onFinished(pages);
    }

    @Override
    public void onWriteFailed(CharSequence error) {
        listener.onFailed(error);
    }
}
