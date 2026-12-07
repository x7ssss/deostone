package io.deostone.client.mixin;

import io.deostone.client.modules.FastReloadState;
import net.minecraft.client.resource.manager.ResourceManager;
import net.minecraft.client.sound.system.SoundManager;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(SoundManager.class)
public abstract class MixinSoundManager {
    @Inject(
            method = "reload(Lnet/minecraft/client/resource/manager/ResourceManager;)V",
            at = @At("HEAD"),
            cancellable = true
    )
    private void deostone$skipSoundResetDuringTextureReload(ResourceManager resourceManager, CallbackInfo ci) {
        if (FastReloadState.suppressSoundReload) {
            ci.cancel();
        }
    }
}
