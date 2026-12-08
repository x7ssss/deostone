package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
public abstract class ScreenClarityMixin {
    @Inject(method = "extractTextureOverlay", at = @At("HEAD"), cancellable = true)
    private void deostone$skipPumpkinOverlay(
            GuiGraphicsExtractor graphics,
            Identifier location,
            float alpha,
            CallbackInfo ci
    ) {
        if (location == null || !location.getPath().contains("pumpkinblur")) {
            return;
        }
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null || !registry.isEnabled(ModuleRegistry.SCREEN_CLARITY)) {
            return;
        }
        DeostoneModule mod = registry.get(ModuleRegistry.SCREEN_CLARITY);
        if (mod != null && mod.state().noPumpkinBlur) {
            ci.cancel();
        }
    }

    @Inject(method = "extractVignette", at = @At("HEAD"), cancellable = true)
    private void deostone$skipVignette(GuiGraphicsExtractor graphics, Entity cameraEntity, CallbackInfo ci) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null || !registry.isEnabled(ModuleRegistry.SCREEN_CLARITY)) {
            return;
        }
        DeostoneModule mod = registry.get(ModuleRegistry.SCREEN_CLARITY);
        if (mod != null && mod.state().noVignette) {
            ci.cancel();
        }
    }
}
