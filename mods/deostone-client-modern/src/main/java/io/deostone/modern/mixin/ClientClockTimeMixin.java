package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.ClientClockManager;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ClientClockManager.ClientClockInstance.class)
public abstract class ClientClockTimeMixin {
    @Inject(method = "totalTicks", at = @At("RETURN"), cancellable = true)
    private void deostone$overrideClockTicks(CallbackInfoReturnable<Long> cir) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null) {
            return;
        }
        long override = registry.resolveTimeOverrideTicks();
        if (override >= 0L) {
            cir.setReturnValue(override);
        }
    }

    @Inject(method = "partialTick", at = @At("RETURN"), cancellable = true)
    private void deostone$overridePartialTick(CallbackInfoReturnable<Float> cir) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry != null && registry.resolveTimeOverrideTicks() >= 0L) {
            cir.setReturnValue(0.0f);
        }
    }
}
