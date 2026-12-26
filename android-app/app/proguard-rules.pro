# AuraWave Android Release R8 Obfuscation Rules (OWASP MASVS-RESILIENCE)
-keepattributes Signature,InnerClasses,EnclosingMethod,RuntimeVisibleAnnotations
-keep class dev.aurawave.core.ModelsKt { *; }
-keep class dev.aurawave.core.Track { *; }
-keep class dev.aurawave.core.LyricLine { *; }
-keep class dev.aurawave.core.YouTubeMusicClient { *; }
-keep class dev.aurawave.core.EncryptedVault { *; }
-keep class dev.aurawave.app.PlaybackService { *; }
-dontwarn org.json.**
