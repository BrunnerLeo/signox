import java.util.Properties

plugins {
    id("com.android.application")
}

/** Signing data comes from a file outside version control, if present. */
val signing = rootDir.resolve("keystore.properties").takeIf { it.exists() }
    ?.let { file -> Properties().apply { file.inputStream().use(::load) } }

android {
    namespace = "org.signox.player"
    compileSdk = 36

    defaultConfig {
        applicationId = "org.signox.player"
        minSdk = 26
        targetSdk = 36
        // A release needs a higher number than the installed app: -Psignox.versionCode=4
        versionCode = (findProperty("signox.versionCode") as String?)?.toInt() ?: 3
        versionName = "0.2.0"
    }
    signingConfigs {
        if (signing != null) create("release") {
            storeFile = rootDir.resolve(signing.getProperty("storeFile"))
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
    implementation(project(":core"))
    implementation("androidx.media3:media3-exoplayer:1.11.2")
    constraints {
        implementation("com.google.guava:guava:33.8.0-android") {
            because("Media3 asks for a version with GHSA-xxph-c9ww-hj94")
        }
    }
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.18.1")
}
