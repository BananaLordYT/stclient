package dev.stclient.social.mc;

import com.mojang.blaze3d.platform.NativeImage;
import dev.stclient.social.Social;
import dev.stclient.social.ui.Platform;
import dev.stclient.social.ui.SelfTest;
import dev.stclient.social.ui.SocialUi;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.events.GuiEventListener;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.sounds.SoundEvents;
import net.minecraft.util.Util;

final class McPlatform implements Platform, SelfTest.Hooks {
    private static Minecraft mc() { return Minecraft.getInstance(); }

    @Override public String clipboard() { return mc().keyboardHandler.getClipboard(); }
    @Override public void setClipboard(String s) { mc().keyboardHandler.setClipboard(s); }
    /** 26.2 opens links through Util.getPlatform(), 26.3 through Blaze3D: use whichever this game has. */
    @Override public void openUrl(String url) {
        if (!url.startsWith("https://")) return;
        java.net.URI uri = java.net.URI.create(url);
        try {
            Class.forName("com.mojang.blaze3d.Blaze3D").getMethod("openUri", java.net.URI.class).invoke(null, uri);
        } catch (ReflectiveOperationException e) {
            try {
                Object os = Util.class.getMethod("getPlatform").invoke(null);
                os.getClass().getMethod("openUri", java.net.URI.class).invoke(os, uri);
            } catch (ReflectiveOperationException e2) { Social.log("could not open " + url + ": " + e2); }
        }
    }
    @Override
    public void sound(String kind) {
        if ("notify".equals(kind)) mc().getSoundManager().play(SimpleSoundInstance.forUI(SoundEvents.NOTE_BLOCK_BELL.value(), 1.6f, 0.45f));
        else mc().getSoundManager().play(SimpleSoundInstance.forUI(SoundEvents.UI_BUTTON_CLICK, 1.0f));
    }
    @Override public void close() { if (mc().gui.screen() instanceof McScreen) mc().gui.screen().onClose(); }
    @Override public boolean inGame() { return mc().level != null; }

    // ---------------------------------------------------------------- self-test
    @Override
    public void screenshot(Path file) {
        Screenshot.takeScreenshot(mc().gameRenderer.mainRenderTarget(), (NativeImage img) -> {
            try { Files.createDirectories(file.getParent()); img.writeToFile(file); } catch (Exception e) { Social.log("screenshot failed: " + e); }
            finally { img.close(); }
        });
    }
    @Override public void setGuiScale(int scale) { mc().options.guiScale().set(scale); mc().resizeGui(); }
    @Override public int maxGuiScale() { return mc().getWindow().calculateScale(0, mc().isEnforceUnicode()); }
    @Override public void openTitle() { mc().gui.setScreen(new TitleScreen()); }
    @Override public void openSocial() { mc().gui.setScreen(new McScreen(new TitleScreen(), null)); }
    @Override public SocialUi socialUi() { return mc().gui.screen() instanceof McScreen ? ((McScreen) mc().gui.screen()).ui : null; }
    @Override
    public List<int[]> titleWidgets() {
        List<int[]> out = new ArrayList<>();
        if (!(mc().gui.screen() instanceof TitleScreen)) return out;
        for (GuiEventListener l : mc().gui.screen().children()) {
            if (!(l instanceof AbstractWidget)) continue;
            AbstractWidget w = (AbstractWidget) l;
            if (!w.visible) continue;
            int kind = w == Title.button ? 1 : Title.isRealms(w) ? 2 : 0;
            out.add(new int[]{w.getX(), w.getY(), w.getWidth(), w.getHeight(), kind});
        }
        return out;
    }
    @Override public int[] screenSize() { return new int[]{mc().getWindow().getGuiScaledWidth(), mc().getWindow().getGuiScaledHeight()}; }
    /** Whether Minecraft's text input (SDL) is switched on: typed characters only arrive while it is. */
    @Override public boolean textInputOn() {
        try {
            Object t = mc().getClass().getMethod("textInputManager").invoke(mc());
            java.lang.reflect.Field f = t.getClass().getDeclaredField("textInputEnabled");
            f.setAccessible(true);
            return f.getBoolean(t);
        } catch (ReflectiveOperationException e) { Social.log("textInputOn: " + e); return false; }
    }
    @Override public void screenType(String text) {
        net.minecraft.client.gui.screens.Screen sc = mc().gui.screen();
        if (sc != null) text.codePoints().forEach(cp -> sc.charTyped(new net.minecraft.client.input.CharacterEvent(cp)));
    }
    @Override public void screenKey(String key) {
        net.minecraft.client.gui.screens.Screen sc = mc().gui.screen();
        int k = key.equals("enter") ? com.mojang.blaze3d.platform.InputConstants.KEY_RETURN : com.mojang.blaze3d.platform.InputConstants.KEY_BACKSPACE;
        if (sc != null) sc.keyPressed(new net.minecraft.client.input.KeyEvent(k, 0, 0));
    }
    @Override public void screenClick(double x, double y) {
        net.minecraft.client.gui.screens.Screen sc = mc().gui.screen();
        if (sc != null) sc.mouseClicked(new net.minecraft.client.input.MouseButtonEvent(x, y, new net.minecraft.client.input.MouseButtonInfo(0, 0)), false);
    }
    @Override public boolean loading() { return mc().gui.overlay() != null; }
    @Override public void quit() { mc().stop(); }
}
