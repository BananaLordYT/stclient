package dev.stclient.social.mc.mixin;

import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** Tells the pop-ups how far down Minecraft's own toasts reach (32 px slots), so ours stack below them. */
@Mixin(targets = "net.minecraft.client.gui.components.toasts.ToastManager$ToastInstance")
public abstract class ToastMixin {
    @Shadow @Final private int firstSlotIndex;
    @Shadow @Final private int occupiedSlotCount;

    @Inject(method = "extractRenderState", at = @At("HEAD"), require = 0)
    private void stclient$slot(CallbackInfo ci) { if (dev.stclient.social.Social.broken) return; try {
        dev.stclient.social.ui.Overlay.vanillaToast(firstSlotIndex + occupiedSlotCount);
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}
}
