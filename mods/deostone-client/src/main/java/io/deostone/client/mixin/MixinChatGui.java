package io.deostone.client.mixin;

import io.deostone.client.DeostoneClientMod;
import net.minecraft.client.gui.ChatMessage;
import net.minecraft.client.gui.chat.ChatGui;
import net.minecraft.text.Text;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

import java.util.List;

@Mixin(ChatGui.class)
public abstract class MixinChatGui {
    @Shadow
    @Final
    private List<ChatMessage> messages;

    @Shadow
    @Final
    private List<ChatMessage> trimmedMessages;

    @Shadow
    protected abstract void addMessage(Text text, int messageId, int time, boolean refresh);

    @Unique
    private String deostone$lastPlainText = null;
    @Unique
    private int deostone$repeatCount = 1;
    @Unique
    private int deostone$lastTrimmedCount = 0;
    @Unique
    private int deostone$preAddTrimmedSize = 0;
    @Unique
    private boolean deostone$bypassStack = false;

    @Inject(method = "clear()V", at = @At("HEAD"))
    private void deostone$resetChatStackState(CallbackInfo ci) {
        this.deostone$lastPlainText = null;
        this.deostone$repeatCount = 1;
        this.deostone$lastTrimmedCount = 0;
    }

    @Inject(method = "addMessage(Lnet/minecraft/text/Text;IIZ)V", at = @At("HEAD"), cancellable = true)
    private void deostone$stackDuplicateMessages(Text text, int messageId, int time, boolean refresh, CallbackInfo ci) {
        if (this.deostone$bypassStack) {
            return;
        }
        if (refresh || messageId != 0 || text == null || !DeostoneClientMod.profile().chatQol) {
            this.deostone$lastPlainText = null;
            this.deostone$repeatCount = 1;
            this.deostone$lastTrimmedCount = 0;
            return;
        }

        String plain = text.getString();
        if (plain == null || plain.trim().isEmpty()) {
            this.deostone$lastPlainText = null;
            this.deostone$repeatCount = 1;
            this.deostone$lastTrimmedCount = 0;
            return;
        }

        if (plain.equals(this.deostone$lastPlainText) && !this.messages.isEmpty()) {
            int removeTrimmed = Math.min(this.deostone$lastTrimmedCount, this.trimmedMessages.size());
            for (int i = 0; i < removeTrimmed; i++) {
                this.trimmedMessages.remove(0);
            }
            this.messages.remove(0);

            this.deostone$repeatCount++;
            Text stacked = text.copy().append(" \u00A78[x" + this.deostone$repeatCount + "]");
            int before = this.trimmedMessages.size();
            this.deostone$bypassStack = true;
            try {
                this.addMessage(stacked, messageId, time, false);
            } finally {
                this.deostone$bypassStack = false;
            }
            this.deostone$lastTrimmedCount = Math.max(1, this.trimmedMessages.size() - before);
            ci.cancel();
            return;
        }

        this.deostone$preAddTrimmedSize = this.trimmedMessages.size();
        this.deostone$lastPlainText = plain;
        this.deostone$repeatCount = 1;
    }

    @Inject(method = "addMessage(Lnet/minecraft/text/Text;IIZ)V", at = @At("RETURN"))
    private void deostone$recordAddedLineCount(Text text, int messageId, int time, boolean refresh, CallbackInfo ci) {
        if (!this.deostone$bypassStack && !refresh && messageId == 0 && DeostoneClientMod.profile().chatQol
                && this.deostone$lastPlainText != null && this.deostone$repeatCount == 1) {
            this.deostone$lastTrimmedCount = Math.max(0, this.trimmedMessages.size() - this.deostone$preAddTrimmedSize);
        }
    }

    @Redirect(
            method = "addMessage(Lnet/minecraft/text/Text;IIZ)V",
            at = @At(
                    value = "INVOKE",
                    target = "Ljava/util/List;size()I"
            )
    )
    private int deostone$unlimitedScrollbackHistory(List<?> list) {
        int size = list.size();
        if (DeostoneClientMod.profile().chatQol) {
            return Math.min(size, 100);
        }
        return size;
    }
}
