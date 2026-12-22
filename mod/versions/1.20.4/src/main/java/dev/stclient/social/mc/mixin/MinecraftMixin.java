package dev.stclient.social.mc.mixin;

import dev.stclient.social.ui.SelfTest;
import net.minecraft.client.Minecraft;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Minecraft.class)
public abstract class MinecraftMixin {
    @Inject(method = "tick", at = @At("HEAD"))
    private void stclient$tick(CallbackInfo ci) { if (dev.stclient.social.Social.broken) return; try { if (SelfTest.active()) SelfTest.tick(); } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}
}
