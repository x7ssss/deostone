package io.deostone.modern.mixin;

import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.ModuleRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.network.protocol.game.ClientboundEntityEventPacket;
import net.minecraft.world.entity.EntityEvent;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientPacketListener.class)
public abstract class TotemPopMixin {
    @Inject(method = "handleEntityEvent", at = @At("TAIL"))
    private void deostone$onTotemPop(ClientboundEntityEventPacket packet, CallbackInfo ci) {
        if (packet.getEventId() == EntityEvent.PROTECTED_FROM_DEATH) {
            Minecraft mc = Minecraft.getInstance();
            if (mc.level != null && mc.player != null && packet.getEntity(mc.level) == mc.player) {
                ModuleRegistry registry = DeostoneModernClient.registry();
                if (registry != null && registry.isEnabled(ModuleRegistry.TOTEM_COUNTER)) {
                    registry.notifyTotemPop();
                }
            }
        }
    }
}
