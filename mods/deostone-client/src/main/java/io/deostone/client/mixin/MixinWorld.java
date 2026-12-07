package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.config.ProfileConfig;
import io.deostone.client.modules.ClientPresets;
import net.minecraft.world.World;
import net.minecraft.world.WorldData;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(World.class)
public abstract class MixinWorld {
    @Shadow
    @Final
    public boolean isClient;

    @Redirect(
            method = "getTimeOfDay()J",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/world/WorldData;getTimeOfDay()J"
            )
    )
    private long deostone$overrideWorldTimeLong(WorldData data) {
        if (this.isClient) {
            ProfileConfig profile = DeostoneClientMod.profile();
            if (profile.timeWeatherChanger) {
                long custom = ClientPresets.timeTicksForPreset(profile.timePreset);
                if (custom >= 0L) {
                    return custom;
                }
            }
        }
        return data.getTimeOfDay();
    }

    @Redirect(
            method = "getTimeOfDay(F)F",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/world/WorldData;getTimeOfDay()J"
            )
    )
    private long deostone$overrideWorldTimeFloat(WorldData data) {
        if (this.isClient) {
            ProfileConfig profile = DeostoneClientMod.profile();
            if (profile.timeWeatherChanger) {
                long custom = ClientPresets.timeTicksForPreset(profile.timePreset);
                if (custom >= 0L) {
                    return custom;
                }
            }
        }
        return data.getTimeOfDay();
    }

    @Inject(method = "getRain(F)F", at = @At("HEAD"), cancellable = true)
    private void deostone$disableClientRain(float tickDelta, CallbackInfoReturnable<Float> cir) {
        if (this.isClient) {
            ProfileConfig profile = DeostoneClientMod.profile();
            if (profile.timeWeatherChanger && profile.disableWeather) {
                cir.setReturnValue(0.0f);
            }
        }
    }

    @Inject(method = "getThunder(F)F", at = @At("HEAD"), cancellable = true)
    private void deostone$disableClientThunder(float tickDelta, CallbackInfoReturnable<Float> cir) {
        if (this.isClient) {
            ProfileConfig profile = DeostoneClientMod.profile();
            if (profile.timeWeatherChanger && profile.disableWeather) {
                cir.setReturnValue(0.0f);
            }
        }
    }
}
