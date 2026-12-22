package dev.stclient.social.mc;

import dev.stclient.social.ui.Recorder;
import dev.stclient.social.ui.SelfTest;
import dev.stclient.social.ui.SocialUi;
import com.mojang.blaze3d.vertex.PoseStack;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.network.chat.Component;

/** Hosts the shared social UI as a Minecraft screen. */
public final class McScreen extends Screen {
    private final Screen parent;
    final SocialUi ui = new SocialUi();

    public McScreen(Screen parent, String conversation) {
        super(new net.minecraft.network.chat.TextComponent("STClient Social"));
        this.parent = parent;
        if (conversation != null) ui.openChat(conversation);
    }

    @Override protected void init() { ui.init(width, height); }

    @Override
    public void render(PoseStack g, int mx, int my, float delta) {
        renderBackground(g);
        super.render(g, mx, my, delta);
        McGfx gfx = new McGfx(g);
        if (SelfTest.active()) { Recorder r = new Recorder(gfx); ui.render(r, mx, my); SelfTest.lastFrame = r; }
        else ui.render(gfx, mx, my);
    }

    @Override public boolean mouseClicked(double x, double y, int button) { return ui.mouseClicked(x, y, button) || super.mouseClicked(x, y, button); }
    @Override public boolean mouseScrolled(double x, double y, double v) { return ui.mouseScrolled(x, y, v) || super.mouseScrolled(x, y, v); }
    @Override public boolean keyPressed(int key, int scan, int mods) { return ui.keyPressed(key, mods) || super.keyPressed(key, scan, mods); }
    @Override public boolean charTyped(char c, int mods) { return ui.charTyped(c) || super.charTyped(c, mods); }
    @Override public boolean isPauseScreen() { return false; }
    @Override public void onClose() { minecraft.setScreen(parent); }
    @Override public void removed() { ui.removed(); }
}
