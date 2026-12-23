package dev.stclient.social.mc.mixin;

import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/** Tells the pop-ups how far down Minecraft's own toasts reach (32 px slots), so ours stack below them. */
@Mixin(targets = "net.minecraft.client.gui.components.toasts.ToastComponent$ToastInstance")
public abstract class ToastMixin {
    @Shadow @Final int index;
    @Shadow @Final int slotCount;

    @Inject(method = "render", at = @At("HEAD"), require = 0)
    private void stclient$slot(CallbackInfoReturnable<Boolean> ci) { if (dev.stclient.social.Social.broken) return; try {
        dev.stclient.social.ui.Overlay.vanillaToast(index + slotCount);
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}
}
