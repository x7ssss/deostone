package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.hud.KeystrokesOverlay;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.MouseHandler;
import net.minecraft.client.input.MouseButtonInfo;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(MouseHandler.class)
public abstract class MouseScrollMixin {
    @Shadow
    @Final
    private Minecraft minecraft;

    @Inject(method = "onScroll", at = @At("HEAD"), cancellable = true)
    private void deostone$adjustZoomOnScroll(long window, double xOffset, double yOffset, CallbackInfo ci) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry != null && minecraft.gui.screen() == null && registry.isZoomHeld() && yOffset != 0.0) {
            registry.adjustZoomScroll(yOffset);
            ci.cancel();
        }
    }

    @Inject(method = "onButton", at = @At("HEAD"))
    private void deostone$recordKeystrokesClick(long window, MouseButtonInfo info, int action, CallbackInfo ci) {
        if (action == 1 || action == 0) {
            KeystrokesOverlay.onMouseButton(info.button(), action == 1, minecraft.gui.screen() == null);
        }
    }
}
