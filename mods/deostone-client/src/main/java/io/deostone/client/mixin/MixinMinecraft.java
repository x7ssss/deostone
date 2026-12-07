package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.modules.FastReloadState;
import net.minecraft.client.Minecraft;
import net.minecraft.client.entity.living.player.LocalClientPlayerEntity;
import net.minecraft.client.gui.screen.Screen;
import net.minecraft.client.options.GameOptions;
import net.minecraft.client.resource.manager.ResourceManager;
import net.minecraft.client.sound.system.SoundManager;
import net.minecraft.entity.living.player.PlayerInventory;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Minecraft.class)
public abstract class MixinMinecraft {
    @Shadow
    public LocalClientPlayerEntity player;

    @Shadow
    public Screen screen;

    @Shadow
    public GameOptions options;

    @Shadow
    public abstract SoundManager getSoundManager();

    @Shadow
    public abstract ResourceManager getResourceManager();

    @Shadow
    public abstract void reloadResources();

    @Inject(method = "doAttack()V", at = @At("HEAD"))
    private void deostone$onLeftClick(CallbackInfo ci) {
        DeostoneClientMod.telemetry().onLeftClick();
    }

    @Inject(method = "doUse()V", at = @At("HEAD"))
    private void deostone$onRightClick(CallbackInfo ci) {
        DeostoneClientMod.telemetry().onRightClick();
    }

    @Inject(method = "openScreen(Lnet/minecraft/client/gui/screen/Screen;)V", at = @At("HEAD"))
    private void deostone$onOpenScreen(Screen screen, CallbackInfo ci) {
        if (screen != null) {
            DeostoneClientMod.toggleSprint().onGuiOpened();
        }
    }

    @Inject(method = "tick()V", at = @At("TAIL"))
    private void deostone$clientOnlyBlockHitSwing(CallbackInfo ci) {
        if (this.screen == null
                && this.player != null
                && this.options != null
                && DeostoneClientMod.profile().oldAnimations
                && this.player.isUsingItem()
                && this.options.attackKey.isPressed()
                && this.options.useKey.isPressed()) {
            // Pure client visual arm-swing update (no C0APacketAnimation sent)
            if (!this.player.armSwinging || this.player.armSwingingTicks >= 3 || this.player.armSwingingTicks < 0) {
                this.player.armSwingingTicks = -1;
                this.player.armSwinging = true;
            }
        }
    }

    @Redirect(
            method = "tick()V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/entity/living/player/PlayerInventory;scrollInHotbar(I)V"
            )
    )
    private void deostone$zoomWheelOrHotbar(PlayerInventory inventory, int dWheel) {
        if (DeostoneClientMod.zoom().isZoomActive()) {
            DeostoneClientMod.zoom().onMouseWheel(dWheel);
            return;
        }
        inventory.scrollInHotbar(dWheel);
    }

    @Redirect(
            method = "setWorld(Lnet/minecraft/client/world/ClientWorld;Ljava/lang/String;)V",
            at = @At(
                    value = "INVOKE",
                    target = "Ljava/lang/System;gc()V"
            ),
            require = 0
    )
    private void deostone$skipWorldSwapGc() {
        if (!DeostoneClientMod.profile().optimizedWorldSwap) {
            System.gc();
        }
    }

    @Redirect(
            method = "tick()V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/Minecraft;reloadResources()V",
                    ordinal = 0
            ),
            require = 0
    )
    private void deostone$f3sReloadAudioOnly(Minecraft instance) {
        if (DeostoneClientMod.profile().fastReloads) {
            this.getSoundManager().reload(this.getResourceManager());
        } else {
            instance.reloadResources();
        }
    }

    @Redirect(
            method = "tick()V",
            at = @At(
                    value = "INVOKE",
                    target = "Lnet/minecraft/client/Minecraft;reloadResources()V",
                    ordinal = 1
            ),
            require = 0
    )
    private void deostone$f3tReloadTexturesWithoutSoundReset(Minecraft instance) {
        if (!DeostoneClientMod.profile().fastReloads) {
            instance.reloadResources();
            return;
        }
        FastReloadState.suppressSoundReload = true;
        try {
            instance.reloadResources();
        } finally {
            FastReloadState.suppressSoundReload = false;
        }
    }
}
