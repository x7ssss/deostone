package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import net.minecraft.client.Minecraft;
import net.minecraft.client.render.ProgressRenderer;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

/**
 * Skips blocking progress screen updates during world/server swaps.
 * Automatically yields in DeostoneMixinPlugin when Sarcio is loaded.
 */
@Mixin(Minecraft.class)
public abstract class MixinMinecraftWorldSwap {
    @Redirect(
            method = "setWorld(Lnet/minecraft/client/world/ClientWorld;Ljava/lang/String;)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/render/ProgressRenderer;updateTitle(Ljava/lang/String;)V"
            ),
            require = 0
    )
    private void deostone$skipWorldSwapTitle(ProgressRenderer progress, String title) {
        if (!DeostoneClientMod.profile().optimizedWorldSwap) {
            progress.updateTitle(title);
        }
    }

    @Redirect(
            method = "setWorld(Lnet/minecraft/client/world/ClientWorld;Ljava/lang/String;)V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/render/ProgressRenderer;progressStage(Ljava/lang/String;)V"
            ),
            require = 0
    )
    private void deostone$skipWorldSwapStage(ProgressRenderer progress, String stage) {
        if (!DeostoneClientMod.profile().optimizedWorldSwap) {
            progress.progressStage(stage);
        }
    }
}
