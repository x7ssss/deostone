package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.renderer.LightmapRenderStateExtractor;
import net.minecraft.client.renderer.state.LightmapRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LightmapRenderStateExtractor.class)
public abstract class LightmapFullbrightMixin {
    @Inject(method = "extract", at = @At("TAIL"))
    private void deostone$applyFullbright(LightmapRenderState state, float partialTick, CallbackInfo ci) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry != null && registry.isFullbrightActive()) {
            state.brightness = Math.max(state.brightness, 15.0f);
            state.nightVisionEffectIntensity = Math.max(state.nightVisionEffectIntensity, 1.0f);
            state.needsUpdate = true;
        }
    }
}
