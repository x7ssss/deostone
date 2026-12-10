package io.deostone.modern.mixin;

import com.mojang.blaze3d.platform.InputConstants;
import io.deostone.modern.DeostoneModernClient;
import io.deostone.modern.module.DeostoneModule;
import io.deostone.modern.module.ModuleRegistry;
import io.deostone.modern.qol.ChatQolAccess;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.ChatScreen;
import net.minecraft.client.input.MouseButtonEvent;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ChatScreen.class)
public abstract class ChatQolScreenMixin {
    @Inject(method = "mouseClicked", at = @At("HEAD"), cancellable = true)
    private void deostone$ctrlClickCopyChatLine(MouseButtonEvent event, boolean doubleClick, CallbackInfoReturnable<Boolean> cir) {
        if (event.button() != InputConstants.MOUSE_BUTTON_LEFT || !event.hasControlDown()) {
            return;
        }
        ModuleRegistry registry = DeostoneModernClient.registry();
        if (registry == null || !registry.isEnabled(ModuleRegistry.CHAT_QOL)) {
            return;
        }
        DeostoneModule mod = registry.get(ModuleRegistry.CHAT_QOL);
        if (mod == null || !mod.state().chatCtrlClickCopy) {
            return;
        }
        Minecraft mc = Minecraft.getInstance();
        if (mc.gui.hud.getChat() instanceof ChatQolAccess access) {
            String text = access.deostone$getMessageAt(event.x(), event.y());
            if (text != null && !text.isEmpty()) {
                mc.keyboardHandler.setClipboard(text);
                cir.setReturnValue(true);
            }
        }
    }
}
