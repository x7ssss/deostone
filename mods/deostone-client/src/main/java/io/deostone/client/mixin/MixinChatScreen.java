package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import io.deostone.client.modules.ChatDraftState;
import net.minecraft.client.gui.screen.game.ChatScreen;
import net.minecraft.client.gui.widget.TextFieldWidget;
import org.lwjgl.input.Keyboard;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ChatScreen.class)
public abstract class MixinChatScreen {
    @Shadow
    protected TextFieldWidget chatField;

    @Shadow
    private String initialChatText;

    @Unique
    private boolean deostone$explicitDismiss = false;

    @Inject(method = "init()V", at = @At("RETURN"))
    private void deostone$restoreDraftOnInit(CallbackInfo ci) {
        this.deostone$explicitDismiss = false;
        if (!DeostoneClientMod.profile().chatQol || this.chatField == null) {
            return;
        }
        if (this.initialChatText == null || this.initialChatText.isEmpty()) {
            String draft = ChatDraftState.consumeDraftIfPresent();
            if (!draft.isEmpty()) {
                this.chatField.setText(draft);
            }
        }
    }

    @Inject(method = "keyPressed(CI)V", at = @At("HEAD"))
    private void deostone$trackExplicitClose(char chr, int key, CallbackInfo ci) {
        if (key == Keyboard.KEY_ESCAPE || key == Keyboard.KEY_RETURN || key == Keyboard.KEY_NUMPADENTER) {
            this.deostone$explicitDismiss = true;
            ChatDraftState.clear();
        }
    }

    @Inject(method = "removed()V", at = @At("HEAD"))
    private void deostone$saveDraftOnLobbySwitch(CallbackInfo ci) {
        if (DeostoneClientMod.profile().chatQol && !this.deostone$explicitDismiss && this.chatField != null) {
            ChatDraftState.saveDraft(this.chatField.getText());
        }
    }
}
