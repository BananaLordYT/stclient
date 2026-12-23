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
        int k = key.equals("enter") ? com.mojang.blaze3d.platform.InputConstants.KEY_RETURN : key.equals("escape") ? com.mojang.blaze3d.platform.InputConstants.KEY_ESCAPE : com.mojang.blaze3d.platform.InputConstants.KEY_BACKSPACE;
        if (sc != null) sc.keyPressed(new net.minecraft.client.input.KeyEvent(k, 0, 0));
    }
    /** A real click: Minecraft's own mouse handler, at the spot in window pixels, press then release. */
    @Override public void screenClick(double x, double y) {
        try {
            com.mojang.blaze3d.platform.Window w = mc().getWindow();
            double px = x * w.getScreenWidth() / w.getGuiScaledWidth(), py = y * w.getScreenHeight() / w.getGuiScaledHeight();
            Object mh = mc().mouseHandler;
            for (java.lang.reflect.Method m : mh.getClass().getDeclaredMethods()) {
                if (!m.getName().equals("onMove")) continue;
                m.setAccessible(true);
                if (m.getParameterCount() == 5) m.invoke(mh, w.handle(), px, py, 0.0, 0.0); else m.invoke(mh, w.handle(), px, py);
            }
            java.lang.reflect.Method b = mh.getClass().getDeclaredMethod("onButton", long.class, net.minecraft.client.input.MouseButtonInfo.class, int.class);
            b.setAccessible(true);
            b.invoke(mh, w.handle(), new net.minecraft.client.input.MouseButtonInfo(com.mojang.blaze3d.platform.InputConstants.MOUSE_BUTTON_LEFT, 0), 1);
            b.invoke(mh, w.handle(), new net.minecraft.client.input.MouseButtonInfo(com.mojang.blaze3d.platform.InputConstants.MOUSE_BUTTON_LEFT, 0), 0);
        } catch (ReflectiveOperationException e) { throw new RuntimeException("could not click like a player", e); }
    }
    @Override public boolean realInput() { return true; }
    @Override public boolean loading() { return mc().gui.overlay() != null; }
    @Override public void quit() { mc().stop(); }

    // ---------------------------------------------------------------- self-test: a singleplayer world
    private boolean creating;
    /** Creates a fresh singleplayer world the way the Create New World screen does; true once the player is in it. */
    @Override
    public boolean playWorld() {
        if (mc().level != null && mc().player != null) return true;
        Object sc = mc().gui.screen();
        try {
            if (sc instanceof net.minecraft.client.gui.screens.worldselection.CreateWorldScreen) {
                if (!creating) {
                    creating = true;
                    java.lang.reflect.Method m = net.minecraft.client.gui.screens.worldselection.CreateWorldScreen.class.getDeclaredMethod("onCreate");
                    m.setAccessible(true);
                    m.invoke(sc);
                }
            } else if (!creating && sc instanceof TitleScreen) {
                for (java.lang.reflect.Method m : net.minecraft.client.gui.screens.worldselection.CreateWorldScreen.class.getMethods()) {
                    if (!m.getName().equals("openFresh") || m.getParameterCount() != 2) continue;
                    Object parent = m.getParameterTypes()[1] == Runnable.class ? (Runnable) () -> openTitle() : new TitleScreen();
                    m.invoke(null, mc(), parent);
                    break;
                }
            }
        } catch (ReflectiveOperationException e) { throw new RuntimeException("could not create a world", e); }
        return false;
    }
    @Override public boolean worldSupported() { return true; }
    @Override public void vanillaToast() { net.minecraft.client.gui.components.toasts.SystemToast.addOrUpdate(mc().gui.toastManager(), net.minecraft.client.gui.components.toasts.SystemToast.SystemToastId.NARRATOR_TOGGLE, net.minecraft.network.chat.Component.literal("A Minecraft toast"), net.minecraft.network.chat.Component.literal("STClient pop-ups go below")); }
    @Override public void playOn() { mc().gui.setScreen(null); }
    @Override public boolean screenOpen() { return mc().gui.screen() != null; }
    @Override public void openPause() { mc().pauseGame(false); }
    @Override public boolean pauseOpen() { return mc().gui.screen() instanceof net.minecraft.client.gui.screens.PauseScreen; }
    @Override
    public List<int[]> pauseWidgets() {
        List<int[]> out = new ArrayList<>();
        if (!pauseOpen()) return out;
        for (GuiEventListener l : mc().gui.screen().children()) {
            if (!(l instanceof AbstractWidget) || !((AbstractWidget) l).visible) continue;
            AbstractWidget w = (AbstractWidget) l;
            out.add(new int[]{w.getX(), w.getY(), w.getWidth(), w.getHeight(), w == Title.pauseButton ? 1 : 0});
        }
        return out;
    }
    @Override public boolean pressPauseButton() { AbstractWidget b = Title.pauseButton; if (b == null) return false; screenClick(b.getX() + b.getWidth() / 2.0, b.getY() + b.getHeight() / 2.0); return true; }
}
