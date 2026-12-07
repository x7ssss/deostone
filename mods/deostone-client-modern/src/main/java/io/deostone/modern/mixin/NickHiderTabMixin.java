package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.PlayerTabOverlay;
import net.minecraft.client.multiplayer.PlayerInfo;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(PlayerTabOverlay.class)
public abstract class NickHiderTabMixin {
    @Shadow
    @Final
    private Minecraft minecraft;

    @Inject(method = "getNameForDisplay", at = @At("RETURN"), cancellable = true)
    private void deostone$maskTabName(PlayerInfo info, CallbackInfoReturnable<Component> cir) {
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null || minecraft.getUser() == null) {
            return;
        }
        Component masked = registry.maskUsername(cir.getReturnValue(), minecraft.getUser().getName());
        if (masked != cir.getReturnValue()) {
            cir.setReturnValue(masked);
        }
    }
}
