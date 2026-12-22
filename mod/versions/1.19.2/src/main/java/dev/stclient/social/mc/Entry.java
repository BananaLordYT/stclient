package dev.stclient.social.mc;

import dev.stclient.social.Social;
import dev.stclient.social.ui.SelfTest;
import dev.stclient.social.ui.Ui;
import net.fabricmc.api.ClientModInitializer;
import net.minecraft.client.Minecraft;

public class Entry implements ClientModInitializer {
    @Override
    public void onInitializeClient() {
        McPlatform p = new McPlatform();
        Ui.platform = p;
        SelfTest.hooks = p;
        Social.init(Minecraft.getInstance().gameDirectory.toPath().resolve("config").resolve("stclient"));
    }
}
