package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.Camera;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Camera.class)
public abstract class CameraZoomMixin {
    @Unique
    private long deostone$lastFrameNs = 0L;

    @Inject(method = "calculateFov", at = @At("RETURN"), cancellable = true)
    private void deostone$applySmoothZoom(float partialTick, CallbackInfoReturnable<Float> cir) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null) {
            return;
        }
        long now = System.nanoTime();
        double dt = deostone$lastFrameNs == 0L ? 0.016 : (now - deostone$lastFrameNs) / 1_000_000_000.0;
        deostone$lastFrameNs = now;

        double mult = registry.stepZoomMultiplier(dt);
        if (mult < 0.999) {
            cir.setReturnValue((float) (cir.getReturnValue() * mult));
        }
    }
}
