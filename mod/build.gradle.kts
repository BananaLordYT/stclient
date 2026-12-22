// STClient in-game social mod: a shared Java 8 core + UI, and one thin Fabric adapter per Minecraft version family.
plugins {
    id("net.fabricmc.fabric-loom-remap") version "1.19.7" apply false
    id("net.fabricmc.fabric-loom") version "1.19.7" apply false
}

// Copies every version's mod jar into dist/
tasks.register<Copy>("dist") {
    group = "build"
    subprojects.filter { it.path != ":core" }.forEach { p ->
        dependsOn("${p.path}:remapJar".takeIf { p.findProperty("unobfuscated") != "true" } ?: "${p.path}:jar")
        from(p.layout.buildDirectory.dir("libs")) { include("stclient-social-*.jar"); exclude("*-sources.jar") }
    }
    into(layout.projectDirectory.dir("dist"))
}
