package io.deostone.client.mixin;

import net.fabricmc.loader.api.FabricLoader;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;

import java.util.List;
import java.util.Set;

/**
 * Coordinates Mixin loading with Argentum and Sarcio to avoid colliding on
 * shared vanilla rendering or optimization hooks.
 */
public final class DeostoneMixinPlugin implements IMixinConfigPlugin {
    private boolean sarcioLoaded;
    private boolean argentumLoaded;

    @Override
    public void onLoad(String mixinPackage) {
        FabricLoader loader = FabricLoader.getInstance();
        this.sarcioLoaded = loader.isModLoaded("sarcio");
        this.argentumLoaded = loader.isModLoaded("argentum");
    }

    public boolean isSarcioLoaded() {
        return sarcioLoaded;
    }

    public boolean isArgentumLoaded() {
        return argentumLoaded;
    }

    @Override
    public String getRefMapperConfig() {
        return null;
    }

    @Override
    public boolean shouldApplyMixin(String targetClassName, String mixinClassName) {
        // All Deostone Mixins use surgical @Inject / @ModifyArg / @Redirect without @Overwrite
        // on shared rendering classes, and remain compatible when Argentum or Sarcio are loaded.
        if (argentumLoaded && mixinClassName.endsWith("FallbackRendererMixin")) {
            return false;
        }
        if (sarcioLoaded && (mixinClassName.endsWith("FallbackMemoryMixin")
                || mixinClassName.endsWith("MixinMinecraftWorldSwap")
                || mixinClassName.endsWith("MixinLanguageSelectionListWidget"))) {
            return false;
        }
        return true;
    }

    @Override
    public void acceptTargets(Set<String> myTargets, Set<String> otherTargets) {
    }

    @Override
    public List<String> getMixins() {
        return null;
    }

    @Override
    public void preApply(String targetClassName, ClassNode targetClass, String mixinClassName, IMixinInfo mixinInfo) {
    }

    @Override
    public void postApply(String targetClassName, ClassNode targetClass, String mixinClassName, IMixinInfo mixinInfo) {
    }
}
