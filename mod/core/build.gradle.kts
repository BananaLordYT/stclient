plugins { `java-library` }

repositories { mavenCentral() }

dependencies {
    // Minecraft ships Gson; compile against the oldest one any supported version has (1.14.4: 2.8.0)
    compileOnly("com.google.code.gson:gson:2.8.0")
    testImplementation("com.google.code.gson:gson:2.8.0")
}

java { toolchain { languageVersion.set(JavaLanguageVersion.of(21)) } }
tasks.withType<JavaCompile>().configureEach {
    options.release.set(8)
    options.encoding = "UTF-8"
    options.compilerArgs.addAll(listOf("-Xlint:all,-options,-serial", "-Werror"))
}

// End-to-end test against the fake backend (python3 test-backend/fake_supabase.py)
val selfTest by tasks.registering(JavaExec::class) {
    group = "verification"
    dependsOn("testClasses")
    classpath = sourceSets["test"].runtimeClasspath
    mainClass.set("dev.stclient.social.CoreSelfTest")
    val port = 8793 // not 8791: the in-game test runs its own fake backend there
    args("http://127.0.0.1:$port")
    var server: Process? = null
    doFirst {
        server = ProcessBuilder("python3", rootProject.file("test-backend/fake_supabase.py").path, port.toString()).inheritIO().start()
        Thread.sleep(800)
    }
    doLast { server?.destroy() }
}
