package io.deostone.client.modules;

import net.fabricmc.loader.api.FabricLoader;

/**
 * Coordinates Fullbright lightmap boost with shader mods (auto-pauses when Cera is loaded).
 */
public final class FullbrightManager {
    private final boolean ceraShadersLoaded;

    public FullbrightManager() {
        FabricLoader loader = FabricLoader.getInstance();
        this.ceraShadersLoaded = loader.isModLoaded("cera")
                || loader.isModLoaded("cera-shaders")
                || loader.isModLoaded("cerashaders");
    }

    public boolean isCeraShadersLoaded() {
        return ceraShadersLoaded;
    }

    public boolean isBoostActive(boolean moduleEnabled) {
        return moduleEnabled && !ceraShadersLoaded;
    }
}
