package io.deostone.client.modules;

/**
 * Stores in-progress chat drafts when a server switches lobbies or closes the chat screen unexpectedly.
 */
public final class ChatDraftState {
    private static String savedDraft = "";

    private ChatDraftState() {
    }

    public static void saveDraft(String text) {
        savedDraft = text == null ? "" : text;
    }

    public static String consumeDraftIfPresent() {
        String out = savedDraft;
        savedDraft = "";
        return out;
    }

    public static void clear() {
        savedDraft = "";
    }
}
