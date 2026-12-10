package io.deostone.modern.mixin;

import com.mojang.blaze3d.platform.Window;
import io.deostone.modern.qol.UnfocusedAudioController;
import net.minecraft.client.Minecraft;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Window.class)
public abstract class WindowFocusMixin {
    @Shadow
    private boolean focused;

    @Shadow
    private boolean iconified;

    @Inject(method = "onFocus", at = @At("TAIL"))
    private void deostone$onWindowFocus(boolean focusedNow, CallbackInfo ci) {
        UnfocusedAudioController.onWindowFocusChanged(Minecraft.getInstance(), this.focused && !this.iconified);
    }

    @Inject(method = "onIconified", at = @At("TAIL"))
    private void deostone$onWindowIconified(boolean iconifiedNow, CallbackInfo ci) {
        UnfocusedAudioController.onWindowFocusChanged(Minecraft.getInstance(), this.focused && !this.iconified);
    }
}
