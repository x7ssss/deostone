package io.deostone.modern.qol;

public interface ChatQolAccess {
    /**
     * Resolves the full plain-text chat message under the given GUI-scaled mouse coordinates,
     * or {@code null} if the cursor is outside the visible chat lines.
     */
    String deostone$getMessageAt(double mouseX, double mouseY);
}
