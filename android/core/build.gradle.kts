import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("org.jetbrains.kotlin.jvm")
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_17
        allWarningsAsErrors = true
    }
}
java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}

dependencies {
    // Part of the Android platform, so the APK does not carry it.
    compileOnly("org.json:json:20261213")
    testImplementation("org.json:json:20261213")
    testImplementation("junit:junit:4.13.2")
}

tasks.test {
    val repository = rootDir.parentFile
    val server = providers.environmentVariable("SIGNOX_SERVER_BINARY")
        .orElse(repository.resolve("target/debug/signox-server").path)
    inputs.dir(repository.resolve("testdata"))
    inputs.property("server", server)
    environment("SIGNOX_TESTDATA", repository.resolve("testdata").path)
    environment("SIGNOX_SERVER_BINARY", server.get())
    // The end-to-end tests depend on a program that Gradle does not track.
    outputs.upToDateWhen { false }
    maxParallelForks = 4
    testLogging {
        events("passed", "failed", "skipped")
        exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
    }
}
