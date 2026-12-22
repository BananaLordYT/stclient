pluginManagement {
    repositories {
        maven("https://maven.fabricmc.net/") { name = "Fabric" }
        gradlePluginPortal()
        mavenCentral()
    }
}
rootProject.name = "stclient-social"
include("core")
// one adapter per group of Minecraft versions with the same game code (see versions/*/gradle.properties)
file("versions").listFiles()?.filter { File(it, "gradle.properties").exists() }?.sortedBy { it.name }?.forEach {
    include(":${it.name}")
    project(":${it.name}").projectDir = it
    project(":${it.name}").buildFileName = "../common.gradle"
}
