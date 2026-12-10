package io.deostone.modern.mixin;

import com.mojang.blaze3d.platform.FramerateLimitTracker;
import com.mojang.blaze3d.platform.Window;
import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.Minecraft;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(FramerateLimitTracker.class)
public abstract class UnfocusedFpsMixin {
    @Shadow
    @Final
    private Minecraft minecraft;

    @Shadow
    private int framerateLimit;

    @Shadow
    public abstract FramerateLimitTracker.FramerateThrottleReason getThrottleReason();

    @Inject(method = "getFramerateLimit", at = @At("RETURN"), cancellable = true)
    private void deostone$applyUnfocusedFpsLimit(CallbackInfoReturnable<Integer> cir) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null || !registry.isEnabled(ModuleRegistry.UNFOCUSED_LIMITER)) {
            return;
        }
        DeostoneModule mod = registry.get(ModuleRegistry.UNFOCUSED_LIMITER);
        if (mod == null) {
            return;
        }
        Window window = minecraft.getWindow();
        if (window == null) {
            return;
        }
        int vanillaLimit = cir.getReturnValue();
        FramerateLimitTracker.FramerateThrottleReason reason = getThrottleReason();

        if (window.isIconified()) {
            int target = Math.max(5, Math.min(30, mod.state().minimizedFps));
            int resolved = (reason == FramerateLimitTracker.FramerateThrottleReason.LONG_AFK)
                    ? Math.min(vanillaLimit, target)
                    : Math.min(framerateLimit, target);
            cir.setReturnValue(Math.max(5, resolved));
        } else if (!window.isFocused()) {
            int target = Math.max(10, Math.min(60, mod.state().unfocusedFps));
            // Always defer to stricter vanilla inactivityFpsLimit throttling so they never fight.
            cir.setReturnValue(Math.max(5, Math.min(vanillaLimit, target)));
        }
    }
}
