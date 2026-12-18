import { useEffect, useState } from "react";
import {
  ActivityIndicator,
  KeyboardAvoidingView,
  Linking,
  Platform,
  Pressable,
  ScrollView,
  StyleSheet,
  Text,
  TextInput,
  View,
} from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { StatusBar } from "expo-status-bar";
import * as Location from "expo-location";
import type { Local } from "./address";
import { currentWifi, isLocalHost, isMoli, normalize, probe, type Probe } from "./house";
import { t } from "./texts";

const BG = "#161512";
const GOLD = "#E8B931";
const REPO = "https://github.com/rudy-io/moli-os";

function explain(p: Exclude<Probe, { ok: true }>): string {
  switch (p.why) {
    case "refused":
      return t.refused;
    case "insecure":
      return t.insecure;
    case "not-moli":
      return t.notMoli;
    default:
      return t.unreachable;
  }
}

/** Whether a Moli answers there, 10 s at most. */
async function knock(base: string): Promise<boolean> {
  const abort = new AbortController();
  const timer = setTimeout(() => abort.abort(), 10_000);
  return (await isMoli(base, abort.signal).finally(() => clearTimeout(timer))) === true;
}

/** First screen: which house to open (like Home Assistant's server address). */
export function Welcome({
  initial,
  initialLocal,
  onDone,
}: {
  initial?: string | null;
  initialLocal?: Local | null;
  onDone: (base: string, local: Local | null) => void;
}) {
  const [text, setText] = useState(initial ?? "");
  // The second address, for the house's own Wi-Fi (src/address.ts).
  const [localText, setLocalText] = useState(initialLocal?.base ?? "");
  const [wifi, setWifi] = useState(initialLocal?.wifi ?? "");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<{ message: string; base?: string; local?: Local | null } | null>(null);

  // The Wi-Fi's name, when the phone already tells it (no question here).
  useEffect(() => {
    let live = true;
    currentWifi().then((name) => {
      if (live && name) setWifi((w) => w || name);
    });
    return () => {
      live = false;
    };
  }, []);

  const submit = async () => {
    const base = normalize(text);
    if (!base) {
      setProblem({ message: t.badAddress });
      return;
    }
    let local: Local | null = null;
    if (localText.trim()) {
      const own = normalize(localText);
      if (!own) {
        setProblem({ message: t.badAddress });
        return;
      }
      if (own.startsWith("http:") && !isLocalHost(new URL(own).hostname)) {
        setProblem({ message: t.localNotLocal });
        return;
      }
      if (!wifi.trim()) {
        setProblem({ message: t.wifiMissing });
        return;
      }
      local = { base: own, wifi: wifi.trim() };
    }
    setBusy(true);
    setProblem(null);
    const answer = await probe(base);
    // Opening anyway is offered only where the knock cannot tell: nobody
    // answers (yet), Moli refuses from here, or another address took over
    // (another sign-in in front of the house). Never for a site that plainly
    // is not a Moli, nor unencrypted over the Internet.
    const unsure =
      !answer.ok && (answer.why === "unreachable" || answer.why === "refused" || (answer.why === "not-moli" && answer.elsewhere));
    const stop = (message: string, anyway: boolean) => {
      setBusy(false);
      setProblem({ message, base: anyway ? base : undefined, local });
    };
    if (!answer.ok && !unsure) return stop(explain(answer), false);
    // The Moli of the house's own address, seen from its Wi-Fi: enough to go
    // on, even if the other address needs a VPN that is off.
    let seen = false;
    if (local) {
      const allowed = await Location.requestForegroundPermissionsAsync().catch(() => null);
      if (allowed?.status !== "granted") return stop(t.wifiDenied, true);
      // Checked now only if the phone is on that Wi-Fi.
      if ((await currentWifi()) === local.wifi) {
        seen = await knock(local.base);
        if (!seen) return stop(t.localNotMoli, false);
      }
    }
    if (!answer.ok && !seen) return stop(explain(answer), true);
    setBusy(false);
    onDone(base, local);
  };

  return (
    <SafeAreaView style={styles.root}>
      <StatusBar style="light" />
      <KeyboardAvoidingView style={styles.root} behavior={Platform.OS === "ios" ? "padding" : "height"}>
        <ScrollView contentContainerStyle={styles.body} keyboardShouldPersistTaps="handled">
          <Text style={styles.title}>{t.welcomeTitle}</Text>
          <Text style={styles.text}>{t.welcomeText}</Text>
          <Text style={styles.label}>{t.addressLabel}</Text>
          <TextInput
            style={styles.input}
            value={text}
            onChangeText={(v) => {
              setText(v);
              setProblem(null);
            }}
            placeholder={t.addressPlaceholder}
            placeholderTextColor="#6f685c"
            autoCapitalize="none"
            autoCorrect={false}
            autoComplete="url"
            keyboardType="url"
            textContentType="URL"
            returnKeyType="go"
            onSubmitEditing={submit}
            editable={!busy}
            accessibilityLabel={t.addressLabel}
          />
          <Text style={styles.label}>{t.localLabel}</Text>
          <TextInput
            style={styles.input}
            value={localText}
            onChangeText={(v) => {
              setLocalText(v);
              setProblem(null);
            }}
            placeholder={t.localPlaceholder}
            placeholderTextColor="#6f685c"
            autoCapitalize="none"
            autoCorrect={false}
            keyboardType="url"
            returnKeyType="go"
            onSubmitEditing={submit}
            editable={!busy}
            accessibilityLabel={t.localLabel}
          />
          {localText.trim() !== "" && (
            <>
              <Text style={styles.label}>{t.wifiLabel}</Text>
              <TextInput
                style={styles.input}
                value={wifi}
                onChangeText={(v) => {
                  setWifi(v);
                  setProblem(null);
                }}
                autoCapitalize="none"
                autoCorrect={false}
                maxLength={32}
                returnKeyType="go"
                onSubmitEditing={submit}
                editable={!busy}
                accessibilityLabel={t.wifiLabel}
              />
              <Text style={styles.hint}>{t.wifiHint}</Text>
            </>
          )}
          {problem && <Text style={styles.problem}>{problem.message}</Text>}
          <Pressable style={[styles.go, busy && styles.dim]} onPress={submit} disabled={busy} accessibilityRole="button">
            {busy ? (
              <View style={styles.row}>
                <ActivityIndicator color={BG} />
                <Text style={styles.goText}>{t.checking}</Text>
              </View>
            ) : (
              <Text style={styles.goText}>{t.connect}</Text>
            )}
          </Pressable>
          {problem?.base && (
            <Pressable style={styles.anyway} onPress={() => onDone(problem.base!, problem.local ?? null)} accessibilityRole="button">
              <Text style={styles.anywayText}>{t.openAnyway}</Text>
            </Pressable>
          )}
          <Pressable onPress={() => Linking.openURL(REPO).catch(() => {})} style={styles.help}>
            <Text style={styles.helpText}>{t.help}</Text>
          </Pressable>
        </ScrollView>
      </KeyboardAvoidingView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  root: { flex: 1, backgroundColor: BG },
  body: { flexGrow: 1, justifyContent: "center", paddingHorizontal: 24, paddingVertical: 24 },
  title: { color: "#f3efe6", fontSize: 28, fontWeight: "700" },
  text: { color: "#cfc8ba", fontSize: 15, lineHeight: 21, marginTop: 10 },
  label: { color: "#b9b2a4", fontSize: 13, fontWeight: "600", marginTop: 24, marginBottom: 8 },
  hint: { color: "#8a8376", fontSize: 13, lineHeight: 18, marginTop: 8 },
  input: {
    color: "#f3efe6",
    fontSize: 17,
    borderWidth: 1,
    borderColor: "#3a362f",
    backgroundColor: "#22201c",
    borderRadius: 14,
    paddingHorizontal: 16,
    paddingVertical: 14,
  },
  problem: { color: "#f0a58a", fontSize: 14, lineHeight: 20, marginTop: 12 },
  go: { marginTop: 20, backgroundColor: GOLD, borderRadius: 999, paddingVertical: 14, alignItems: "center" },
  dim: { opacity: 0.8 },
  row: { flexDirection: "row", alignItems: "center", gap: 10 },
  goText: { color: BG, fontSize: 16, fontWeight: "700" },
  anyway: { marginTop: 12, alignItems: "center", paddingVertical: 10 },
  anywayText: { color: GOLD, fontSize: 15, fontWeight: "600" },
  help: { marginTop: 32, alignItems: "center" },
  helpText: { color: "#8a8376", fontSize: 13, textAlign: "center", lineHeight: 18 },
});
