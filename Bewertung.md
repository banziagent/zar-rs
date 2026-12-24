# Bewertung von zar-rs – aktueller Stand

## Kurzurteil

**Der aktuelle `master` hat sich seit der vorgelegten Bewertung deutlich weiterentwickelt.** Die Unterstützung verbreiteter Fremdformate ist breiter: Neben ZIP, 7z und TAR kann ZAR inzwischen auch **RAR5 exportieren und direkt erzeugen**. Der RAR-Import unterstützt passwortgeschützte Einzelarchive samt verschlüsselten Dateien und Headern. Dazu kommen Android-Bindings, mehr Importtreue und weitere Verbesserungen bei Export, Leistung und Bedienung.

Das macht ZAR vielseitiger für Backups und gemischte Abläufe. **Der Kernabstand bleibt aber bestehen:** `.zar` ist ein eigenes Format, und breite unabhängige Unterstützung ist weiterhin nicht belegt. Die aktuelle Formatspezifikation beschreibt zudem Empfänger-Schlüsselmodi noch nicht als vollständiges interoperables Profil.

**Grundlage:** Repository-Dateien und Commits auf `master`, geprüft am 21. Dezember 2026. Die vorgelegte README-, Changelog-, Kompatibilitätsmatrix- und Formatspezifikation wurden abgeglichen. Ich habe den Code weder gebaut noch unabhängig geprüft.

## Wesentliche Änderungen gegenüber der vorherigen Bewertung

- **RAR5-Export und direkte Erzeugung:** `zarc export` und `zarc create` können RAR5 mit nativer RAR- oder Copy-Kompression erzeugen. Optional lassen sich Daten und Header verschlüsseln. RAR-Import unterstützt inzwischen passwortgeschützte Einzelarchive, einschließlich verschlüsselter Dateien und Header. Mehrteilige Archive bleiben außen vor.
- **ZIP, 7z und TAR erweitert:** Die zuvor genannten ZIP-Codecs und Exportmöglichkeiten sind weiterhin dokumentiert. Die CLI kann außerdem gängige Fremdformate direkt aus Quellpfaden erzeugen, ohne zuerst ein ZAR-Archiv anzulegen. TAR unterstützt unter anderem LZMA und Zstandard.
- **Import und Export bewahren mehr Eintragstypen:** ZIP- und 7z-Import unterstützen Symlinks und bestimmte Windows-Reparse-Points. Der Export unterstützt Symlinks, Reparse-Points und Unix-Spezialeinträge auch für RAR5. RAR lehnt Reparse-Points ab und bewahrt keine Geräte-Nummern; importierte Geräte erhalten `0:0`.
- **Kollisionen und vorhandene Zieldateien:** `zarc export` und die GUI bieten Richtlinien wie Fehler, Umbenennen, Überspringen und Überschreiben sowie interaktive Nachfrage. Übersprungene Exporte werden als solche ausgewiesen.
- **Android-Binding:** Ein Kotlin/JNI-AAR richtet sich an Android API 33+ und `arm64-v8a` beziehungsweise `x86_64`; 32-bit ARM wird nicht unterstützt.
- **Leistung und Benchmarks:** Der Changelog dokumentiert Optimierungen für 7z- und TAR.XZ-Ausgabe sowie Extraktion. Die jüngsten Commits beheben außerdem einen Single-Core-Engpass beim 7z-Export und verbessern Benchmark-Abläufe. Das sind Projektangaben, keine unabhängig reproduzierten Messungen.

## Was ZAR gut abdeckt

ZAR verbindet versionierte Commits und Wiederherstellung früherer Zustände mit Deduplizierung, Blockzugriff, Prüfsummen, Recovery-Scans und optionaler authentifizierter Verschlüsselung. CLI, GUI, Bibliothek, Mount-Werkzeuge, Netzwerkdienste und Sprachbindungen nutzen dieselbe Rust-Bibliothek. Die zusätzlichen Import- und Exportwege machen ZAR als Backup-Werkzeug und für kontrollierte Migrationen praktischer.

Die Format-Spezifikation 1.0 beschreibt den physischen Aufbau, Commit-Kette, Frames, Verschlüsselung und logische Header bis Version 11. Sie erleichtert unabhängige Implementierungen, belegt aber weder, dass solche Implementierungen existieren, noch deren Kompatibilität. Die Dateistandard-Spezifikation bezeichnet `application/vnd.zar` weiterhin als vorgeschlagen, nicht als bestätigt registriert.

## Grenzen und Risiken

### Austauschbarkeit bleibt die zentrale Hürde

ZIP, 7z, RAR und TAR werden von vielen Programmen direkt unterstützt. `.zar` benötigt weiterhin ZAR-Software oder eine unabhängige Implementierung. Der neue RAR-Export erweitert die Ausgabeoptionen, ändert aber nichts an der Interoperabilität des ZAR-Formats selbst.

### Formatunterstützung ist nicht grenzenlos

Die Kompatibilitätsmatrix nennt weiterhin relevante Einschränkungen:

- RAR-Import unterstützt keine Mehrvolumenarchive; RAR-Export lehnt Windows-Reparse-Points ab und erhält keine Geräte-Nummern.
- ISO unterstützt keine UDF-only-Images, Links oder Spezialeinträge und ist bei Einträgen, Metadaten und Verzeichnistiefe begrenzt.
- PAX-Metadaten sind nicht immer darstellbar.
- Deflate64 beim ZIP-Export ist auf 64 MiB pro Datei und ZIP32 beschränkt; AES-256 ist damit nicht kombinierbar.

Die Matrix dokumentiert Fähigkeiten und Grenzen, ersetzt aber keine unabhängigen Tests mit großen, repräsentativen Archivkorpora.

### Sicherheits- und Reifeeinschätzung

Das README legt offen, dass Code, Tests, Workflows und Dokumentation weitgehend KI-generiert und nur teilweise manuell geprüft sind. Tests und Coverage-Berichte sind nützliche Hinweise, ersetzen aber kein vollständiges Code-Review oder unabhängiges Sicherheitsaudit.

Die Formatspezifikation stellt klar, dass XXH3-Prüfsummen **nicht kryptografisch** sind. Bei unverschlüsselten Archiven erkennen sie versehentliche Beschädigung, schützen aber nicht vor gezielter Manipulation. Verschlüsselte Daten verwenden AEAD. Außerdem ist das Empfänger-Schlüsselprofil noch nicht vollständig spezifiziert oder implementiert; die Spezifikation warnt ausdrücklich davor, daraus allein eine interoperable Entschlüsselbarkeit abzuleiten.

## Prioritäten für den nächsten Reifeschritt

1. **Unabhängige Implementierungen und Interoperabilitätstests** für das ZAR-Format.
2. **Unabhängige Code- und Sicherheitsprüfung**, ergänzt um Langzeit-, Korruptions- und Wiederherstellungstests.
3. **Tests mit realen Archivkorpora**, insbesondere für RAR5, Deflate64, Reparse-Points und Spezialdateien.
4. **Präzise Erhaltungsmatrix** für Metadaten und Eintragstypen bei jedem Import- und Exportformat.
5. **Vollständiges interoperables Profil für Empfänger-Schlüssel**, falls dieser Modus Teil des zugesagten Formats bleiben soll.

## Fazit

**Seit der vorherigen Bewertung ist ZAR als Werkzeug für gemischte Backup- und Austauschabläufe deutlich vielseitiger geworden.** RAR5-Ein- und Ausgabe sowie passwortgeschützter RAR-Import sind die wichtigsten Ergänzungen; dazu kommen Android-Unterstützung, mehr Erhaltung von Eintragstypen und konfigurierbare Exportregeln.

**ZAR ist damit noch kein universelles Austauschformat.** Die breite externe Unterstützung seines eigenen Formats ist weiterhin nicht belegt, und die genannten Prüf- und Sicherheitsrisiken bestehen. Für ZAR-zentrierte Backups und Umgebungen, in denen passende Software verfügbar ist, ist es bemerkenswert umfangreich. Als allgemeine Alternative zu etablierten Archivformaten braucht es weiterhin unabhängige Leser und verbreitete Integrationen.

[Repository und aktueller Master-Stand](https://github.com/brmmm3/zar-rs) · [Formatspezifikation](https://github.com/brmmm3/zar-rs/blob/master/doc/zar-format-1.0.md) · [Kompatibilitätsmatrix](https://github.com/brmmm3/zar-rs/blob/master/doc/compatibility-matrix.md)