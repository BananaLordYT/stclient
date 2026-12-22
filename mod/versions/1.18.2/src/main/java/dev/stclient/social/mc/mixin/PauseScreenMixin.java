package dev.stclient.social.mc.mixin;

import dev.stclient.social.mc.McGfx;
import dev.stclient.social.mc.McScreen;
import dev.stclient.social.ui.Overlay;
import com.mojang.blaze3d.vertex.PoseStack;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.events.GuiEventListener;
import net.minecraft.client.gui.screens.PauseScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.TranslatableComponent;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** A small STClient button left of "Back to Game", so friends and chats are one click away in-game. */
@Mixin(PauseScreen.class)
public abstract class PauseScreenMixin extends Screen {
    @Unique private Button stclient$button;

    protected PauseScreenMixin(Component title) { super(title); }

    @Inject(method = "init", at = @At("TAIL"))
    private void stclient$init(CallbackInfo ci) { if (dev.stclient.social.Social.broken) return; try {
        stclient$button = null;
        AbstractWidget back = null;
        for (GuiEventListener l : children()) {
            if (l instanceof AbstractWidget && ((AbstractWidget) l).getMessage() instanceof TranslatableComponent
                    && "menu.returnToGame".equals(((TranslatableComponent) ((AbstractWidget) l).getMessage()).getKey())) back = (AbstractWidget) l;
        }
        if (back == null || back.x < 24) return;
        Screen self = this;
        stclient$button = new Button(back.x - 24, back.y, 20, 20, net.minecraft.network.chat.TextComponent.EMPTY, b -> minecraft.setScreen(new McScreen(self, null)));
        addRenderableWidget(stclient$button);
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}

    @Inject(method = "render", at = @At("TAIL"))
    private void stclient$render(PoseStack g, int mx, int my, float delta, CallbackInfo ci) { if (dev.stclient.social.Social.broken) return; try {
        Button b = stclient$button;
        if (b == null) return;
        McGfx gfx = new McGfx(g);
        gfx.logo(b.x + 2, b.y + 2, 16);
        Overlay.badge(gfx, b.x, b.y, b.getWidth());
        if ((mx >= b.x && my >= b.y && mx < b.x + b.getWidth() && my < b.y + b.getHeight())) renderTooltip(g, new net.minecraft.network.chat.TextComponent(Overlay.tooltip()), mx, my);
    } catch (Throwable stclient$t) { dev.stclient.social.Social.failed(stclient$t); }}
}
