package dev.stclient.social.mc;

import dev.stclient.social.ui.TitleLayout;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.events.GuiEventListener;
import net.minecraft.network.chat.contents.TranslatableContents;

/** Finds the Realms button and the icon-button row, and places the STClient button in that row. */
public final class Title {
    private Title() {}
    public static AbstractWidget button;
    /** The STClient button on the pause menu (self-test). */
    public static AbstractWidget pauseButton;

    static boolean key(AbstractWidget w, String k) {
        return w.getMessage().getContents() instanceof TranslatableContents && k.equals(((TranslatableContents) w.getMessage().getContents()).getKey());
    }
    static boolean isRealms(AbstractWidget w) { return key(w, "menu.online"); }

    private static TitleLayout.W wrap(AbstractWidget w) {
        return new TitleLayout.W() {
            public int x() { return w.getX(); }
            public int y() { return w.getY(); }
            public int w() { return w.getWidth(); }
            public int h() { return w.getHeight(); }
            public void setY(int y) { w.setY(y); }
            public void setX(int x) { w.setX(x); }
            public void setW(int n) { w.setWidth(n); }
        };
    }

    /** Returns {x, y, w, h} for the STClient button, or null when there is no Realms button (demo mode). */
    public static int[] place(List<? extends GuiEventListener> children, int screenW) {
        AbstractWidget realms = null, single = null;
        List<TitleLayout.W> all = new ArrayList<>();
        for (GuiEventListener l : children) {
            if (!(l instanceof AbstractWidget)) continue;
            AbstractWidget w = (AbstractWidget) l;
            if (isRealms(w)) realms = w;
            if (key(w, "menu.singleplayer")) single = w;
            all.add(wrap(w));
        }
        if (realms == null) for (GuiEventListener l : children) if (l instanceof AbstractWidget && key((AbstractWidget) l, "menu.multiplayer")) realms = (AbstractWidget) l;
        if (realms == null) return null;
        TitleLayout.W r = null;
        for (TitleLayout.W w : all) if (w.x() == realms.getX() && w.y() == realms.getY() && w.w() == realms.getWidth()) r = w;
        return TitleLayout.place(r, single == null ? null : wrap(single), all, screenW, net.fabricmc.loader.api.FabricLoader.getInstance().isModLoaded("modmenu"));
    }
}
