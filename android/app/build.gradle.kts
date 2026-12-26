import java.util.Properties

plugins {
    id("com.android.application")
}

/** Signing data comes from a file outside version control, if present. */
val signingFile = rootDir.resolve(providers.environmentVariable("SIGNOX_SIGNING_PROPERTIES")
    .getOrElse("keystore.properties")).absoluteFile
val signing = signingFile.takeIf { it.exists() }
    ?.let { file -> Properties().apply { file.inputStream().use(::load) } }

android {
    namespace = "org.signox.player"
    compileSdk = 36

    // Directly distributed APKs must match the reviewed release digest.
    // The optional Play Console dependency block varies across clean builds.
    // Keep platform signing, lint and the checked runtime notices in place.
    dependenciesInfo {
        includeInApk = false
    }

    // Compile the shared sources against android.jar here, so NewApi and
    // platform org.json checks apply to offline sync as well as the UI.
    // :core still compiles and tests the same sources on a plain JVM.
    sourceSets.named("main") {
        kotlin.directories.add("../core/src/main/kotlin")
    }

    defaultConfig {
        applicationId = "org.signox.player"
        minSdk = 26
        targetSdk = 36
        // A release needs a higher number than the installed app: -Psignox.versionCode=5
        versionCode = (findProperty("signox.versionCode") as String?)?.toInt() ?: 4
        versionName = "0.2.1"
    }
    signingConfigs {
        if (signing != null) create("release") {
            storeFile = signingFile.parentFile.resolve(signing.getProperty("storeFile"))
            storePassword = signing.getProperty("storePassword")
            keyAlias = signing.getProperty("keyAlias")
            keyPassword = signing.getProperty("keyPassword")
        }
    }
    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("release")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    testOptions {
        unitTests {
            isIncludeAndroidResources = true
            all {
                it.inputs.dir(rootDir.parentFile.resolve("testdata"))
                it.environment("SIGNOX_TESTDATA", rootDir.parentFile.resolve("testdata").path)
                it.testLogging {
                    events("passed", "failed", "skipped")
                    exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
                }
            }
        }
    }
    lint {
        warningsAsErrors = true
        // New versions appear independently of changes in this project.
        disable += setOf("GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion", "OldTargetApi")
    }
}

dependencies {
    implementation("androidx.media3:media3-exoplayer:1.11.2")
    constraints {
        implementation("com.google.guava:guava:33.8.0-android") {
            because("Media3 asks for a version with GHSA-xxph-c9ww-hj94")
        }
    }
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.18.1")
}
