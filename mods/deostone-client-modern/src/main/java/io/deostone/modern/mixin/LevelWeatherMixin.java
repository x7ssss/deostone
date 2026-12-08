package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.world.level.Level;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Level.class)
public abstract class LevelWeatherMixin {
    @Inject(method = "getRainLevel", at = @At("HEAD"), cancellable = true)
    private void deostone$overrideRainLevel(float delta, CallbackInfoReturnable<Float> cir) {
        Level level = (Level) (Object) this;
        if (!level.isClientSide() || !level.canHaveWeather()) {
            return;
        }
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null) {
            return;
        }
        float override = registry.resolveRainOverride();
        if (override >= 0.0f) {
            cir.setReturnValue(override);
        }
    }

    @Inject(method = "getThunderLevel", at = @At("HEAD"), cancellable = true)
    private void deostone$overrideThunderLevel(float delta, CallbackInfoReturnable<Float> cir) {
        Level level = (Level) (Object) this;
        if (!level.isClientSide() || !level.canHaveWeather()) {
            return;
        }
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null) {
            return;
        }
        if (registry.resolveRainOverride() >= 0.0f) {
            cir.setReturnValue(0.0f);
        }
    }
}
