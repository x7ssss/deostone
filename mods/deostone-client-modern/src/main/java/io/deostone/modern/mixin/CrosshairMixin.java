package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.hud.CrosshairRenderer;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.DeltaTracker;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
public abstract class CrosshairMixin {
    @Shadow
    @Final
    private Minecraft minecraft;

    @Inject(method = "extractCrosshair", at = @At("HEAD"), cancellable = true)
    private void deostone$renderCustomCrosshair(GuiGraphicsExtractor graphics, DeltaTracker deltaTracker, CallbackInfo ci) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null || !registry.isEnabled(ModuleRegistry.CUSTOM_CROSSHAIR)) {
            return;
        }
        if (minecraft.options.getCameraType().isFirstPerson() && minecraft.gui.screen() == null) {
            CrosshairRenderer.render(graphics, registry);
        }
        ci.cancel();
    }
}
