package io.deostone.client.modules;

/**
 * Coordinates F3+T texture reloads without resetting OpenAL inside SoundManager.
 */
public final class FastReloadState {
    public static boolean suppressSoundReload = false;

    private FastReloadState() {
    }
}
