import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import {
  ArrowDownLeft,
  ArrowUpRight,
  Bell,
  BellOff,
  Check,
  Clipboard,
  Copy,
  ExternalLink,
  FileCode2,
  FileUp,
  FolderSync,
  FolderUp,
  History,
  KeyRound,
  Laptop,
  Link2,
  Maximize2,
  MessageSquareText,
  Minimize2,
  Minus,
  Pause,
  Pin,
  Play,
  Plug,
  QrCode,
  RefreshCw,
  Scissors,
  Search,
  Send,
  Settings,
  Shield,
  ShieldAlert,
  ShieldCheck,
  Terminal,
  Wifi,
  X,
  Zap,
} from "lucide-react";
import { ClipboardView } from "./components/ClipboardView";
import { CommandPalette } from "./components/CommandPalette";
import { HistoryView } from "./components/HistoryView";
import {
  AppUpdateModal,
  IncomingOfferModal,
  PairingPinDisplayModal,
  PairingPinInputModal,
} from "./components/Modals";
import { OnboardingWizard } from "./components/OnboardingWizard";
import { PeerChatDrawer } from "./components/PeerChatDrawer";
import { SettingsView } from "./components/SettingsView";
import { SpeedSparkline } from "./components/SpeedSparkline";
import { WebDropModal } from "./components/WebDropModal";
import {
  detectSmartTextContext,
  formatBytes,
  formatEta,
  type AppSettings,
  type AppUpdateReadyEvent,
  type ClipboardHistoryItem,
  type ClipboardNotice,
  type DeviceInfo,
  type DiagnosticBundleReport,
  type GithubUpdateInfo,
  type GithubUpdateProgress,
  type IncomingOfferEvent,
  type IncompleteTransferInfo,
  type LanBenchmarkReport,
  type LanLinkInfo,
  type LicenseStatus,
  type PeerChatMessage,
  type PeerInfo,
  type QuickTextNotice,
  type SecurityShieldStats,
  type SyncActivityLog,
  type TransferHistoryItem,
  type TransferProgressEvent,
  type TrustedPeer,
  type WebDropReceivedNotice,
} from "./types";
import { playNotificationSound } from "./utils/sound";

type Tab = "transfer" | "clipboard" | "history" | "settings";
const MAX_SPARKLINE_SAMPLES = 24;

export default function App() {
  const [license, setLicense] = useState<LicenseStatus | null>(null);
  const [appVersion, setAppVersion] = useState("1.8.0");
  const [deviceInfo, setDeviceInfo] = useState<DeviceInfo | null>(null);
  const [peers, setPeers] = useState<PeerInfo[]>([]);
  const [selectedPeerIds, setSelectedPeerIds] = useState<string[]>([]);
  const [trustedPeers, setTrustedPeers] = useState<TrustedPeer[]>([]);
  const [incompleteTransfers, setIncompleteTransfers] = useState<IncompleteTransferInfo[]>([]);
  const [syncActivityLogs, setSyncActivityLogs] = useState<SyncActivityLog[]>([]);
  const [adaptiveStreams, setAdaptiveStreams] = useState<number>(4);
  const [activeTab, setActiveTab] = useState<Tab>("transfer");
  const [transfers, setTransfers] = useState<Record<string, TransferProgressEvent>>({});
  const [speedSeries, setSpeedSeries] = useState<Record<string, number[]>>({});
  const [history, setHistory] = useState<TransferHistoryItem[]>([]);
  const [clipboardHistory, setClipboardHistory] = useState<ClipboardHistoryItem[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [isDragging, setIsDragging] = useState(false);
  const [hoveredDropPeerId, setHoveredDropPeerId] = useState<string | null>(null);
  const [isMaximized, setIsMaximized] = useState(false);
  const [pendingContextPaths, setPendingContextPaths] = useState<string[]>([]);
  const [toast, setToast] = useState<{ kind: "info" | "error"; text: string } | null>(null);
  const [localIps, setLocalIps] = useState<string[]>([]);
  const [copiedIp, setCopiedIp] = useState(false);
  const [rescanning, setRescanning] = useState(false);
  const [directIp, setDirectIp] = useState("");
  const [connectingIp, setConnectingIp] = useState(false);
  const [firewallReady, setFirewallReady] = useState<boolean | null>(null);
  const [firewallBusy, setFirewallBusy] = useState(false);

  // Command Palette & Per-Peer RAM Chat Drawer
  const [showCommandPalette, setShowCommandPalette] = useState(false);
  const [chatOpen, setChatOpen] = useState(false);
  const [chatPeerId, setChatPeerId] = useState<string | null>(null);
  const [chatByPeer, setChatByPeer] = useState<Record<string, PeerChatMessage[]>>({});
  const [unreadChatByPeer, setUnreadChatByPeer] = useState<Record<string, number>>({});
  const [suppressedOffers, setSuppressedOffers] = useState<IncomingOfferEvent[]>([]);

  // v1.4.0 Telemetry: Security Shield & LAN Link Speed Hint
  const [shieldStats, setShieldStats] = useState<SecurityShieldStats>({
    dropped_udp: 0,
    rejected_tcp: 0,
    total_blocked: 0,
    last_blocked_ip: null,
    last_blocked_at: null,
  });
  const [lanLinkInfo, setLanLinkInfo] = useState<LanLinkInfo | null>(null);

  // Quick Note / Link
  const [quickNoteInput, setQuickNoteInput] = useState("");
  const [sendingNote, setSendingNote] = useState(false);
  const [receivedNote, setReceivedNote] = useState<QuickTextNotice | null>(null);
  const [copiedNote, setCopiedNote] = useState(false);

  // Web Drop QR & Updates (LAN + GitHub Releases)
  const [showWebDrop, setShowWebDrop] = useState(false);
  const [pushingUpdate, setPushingUpdate] = useState(false);
  const [pendingUpdate, setPendingUpdate] = useState<AppUpdateReadyEvent | null>(null);
  const [applyingUpdate, setApplyingUpdate] = useState(false);
  const [githubUpdate, setGithubUpdate] = useState<GithubUpdateInfo | null>(null);
  const [checkingGithubUpdate, setCheckingGithubUpdate] = useState(false);
  const [downloadingGithubUpdate, setDownloadingGithubUpdate] = useState(false);
  const [githubDownloadProgress, setGithubDownloadProgress] =
    useState<GithubUpdateProgress | null>(null);

  // Pairing & incoming offer modal states
  const [pinDisplay, setPinDisplay] = useState<{
    peer_id: string;
    peer_name: string;
    pin: string;
  } | null>(null);
  const [pinInput, setPinInput] = useState<{ peer_id: string; peer_name: string } | null>(null);
  const [pinError, setPinError] = useState<string | null>(null);
  const [pinBusy, setPinBusy] = useState(false);
  const [incomingOffer, setIncomingOffer] = useState<IncomingOfferEvent | null>(null);

  const selectedPeerIdsRef = useRef<string[]>([]);
  selectedPeerIdsRef.current = selectedPeerIds;
  const peersRef = useRef<PeerInfo[]>([]);
  peersRef.current = peers;
  const focusModeRef = useRef<boolean>(false);
  focusModeRef.current = settings?.focus_mode ?? false;
  const soundEnabledRef = useRef<boolean>(true);
  soundEnabledRef.current = (settings?.sound_notifications ?? true) && !focusModeRef.current;
  const chatOpenRef = useRef<boolean>(false);
  chatOpenRef.current = chatOpen;
  const chatPeerIdRef = useRef<string | null>(null);
  chatPeerIdRef.current = chatPeerId;
  const peerCardRefs = useRef<Record<string, HTMLDivElement | null>>({});

  function showToast(text: string, kind: "info" | "error" = "info") {
    setToast({ kind, text });
  }

  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), 4000);
    return () => clearTimeout(t);
  }, [toast]);

  // Initial state hydration
  useEffect(() => {
    (async () => {
      try {
        const [
          lic,
          dev,
          peerList,
          hist,
          clipHist,
          cfg,
          queued,
          ips,
          fwReady,
          ver,
          shield,
          link,
          trusted,
          incomplete,
          syncLogs,
          streams,
        ] = await Promise.all([
          invoke<LicenseStatus>("get_license_status"),
          invoke<DeviceInfo>("get_device_info"),
          invoke<PeerInfo[]>("get_peers"),
          invoke<TransferHistoryItem[]>("get_transfer_history"),
          invoke<ClipboardHistoryItem[]>("get_clipboard_history"),
          invoke<AppSettings>("get_settings"),
          invoke<string[]>("take_pending_send_paths"),
          invoke<string[]>("get_local_ips"),
          invoke<boolean>("get_firewall_status"),
          invoke<string>("get_app_version"),
          invoke<SecurityShieldStats>("get_security_shield_stats"),
          invoke<LanLinkInfo | null>("get_lan_link_info").catch(() => null),
          invoke<TrustedPeer[]>("get_trusted_peers").catch(() => []),
          invoke<IncompleteTransferInfo[]>("get_incomplete_transfers").catch(() => []),
          invoke<SyncActivityLog[]>("get_sync_activity_logs").catch(() => []),
          invoke<number>("get_adaptive_streams").catch(() => 4),
        ]);
        setLicense(lic);
        setDeviceInfo(dev);
        setPeers(peerList);
        setHistory(hist);
        setClipboardHistory(clipHist);
        setSettings(cfg);
        setLocalIps(ips);
        setFirewallReady(fwReady);
        setAppVersion(ver);
        setShieldStats(shield);
        setLanLinkInfo(link);
        setTrustedPeers(trusted);
        setIncompleteTransfers(incomplete);
        setSyncActivityLogs(syncLogs);
        setAdaptiveStreams(streams);
        if (queued.length > 0) setPendingContextPaths(queued);
      } catch (err) {
        showToast(`Lỗi khởi tạo: ${String(err)}`, "error");
      }

      // Silent background check for GitHub Releases update (non-blocking)
      invoke<GithubUpdateInfo>("check_github_update")
        .then((info) => {
          setGithubUpdate(info);
        })
        .catch(() => {});
    })();
  }, []);

  // Global Ctrl+K / Cmd+K shortcut to open Command Palette
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setShowCommandPalette((prev) => !prev);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // Track window maximized state for custom Obsidian titlebar
  useEffect(() => {
    const win = getCurrentWindow();
    void win.isMaximized().then(setIsMaximized).catch(() => {});
    let unlistenResize: (() => void) | null = null;
    void win
      .onResized(() => {
        void win.isMaximized().then(setIsMaximized).catch(() => {});
      })
      .then((fn) => {
        unlistenResize = fn;
      });
    return () => {
      if (unlistenResize) unlistenResize();
    };
  }, []);

  // Sync selectedPeerIds against discovered peers & keep backend updated for hotkeys
  useEffect(() => {
    const validSet = new Set(peers.map((p) => p.device_id));
    setSelectedPeerIds((prev) => {
      const filtered = prev.filter((id) => validSet.has(id));
      const onlineFiltered = filtered.filter(
        (id) => peers.find((p) => p.device_id === id)?.online,
      );
      if (onlineFiltered.length > 0) {
        return filtered.length === prev.length ? prev : filtered;
      }
      const firstOnline = peers.find((p) => p.online);
      if (firstOnline) {
        return filtered.includes(firstOnline.device_id) ? filtered : [firstOnline.device_id];
      }
      return filtered.length === prev.length ? prev : filtered;
    });
  }, [peers]);

  const selectedOnlinePeers = useMemo(
    () => peers.filter((p) => p.online && selectedPeerIds.includes(p.device_id)),
    [peers, selectedPeerIds],
  );

  const selectedPeers = useMemo(
    () => peers.filter((p) => selectedPeerIds.includes(p.device_id)),
    [peers, selectedPeerIds],
  );

  // Keep backend aware of selected peers (for Ctrl+Shift+D, Ctrl+Shift+S, Hot Drop & Live Clipboard Sync)
  useEffect(() => {
    const onlineIds = selectedOnlinePeers.map((p) => p.device_id);
    void invoke("set_selected_peers", { peerIds: onlineIds }).catch(() => {});
  }, [selectedOnlinePeers]);

  // Subscribe to backend real-time events + Tauri v2 native drag-drop
  useEffect(() => {
    const unsubs: Array<() => void> = [];

    (async () => {
      unsubs.push(
        await listen<string>("ljruidrop://network-fingerprint-updated", (e) => {
          setLicense((prev) => (prev ? { ...prev, network_fingerprint: e.payload } : prev));
        }),
      );
      unsubs.push(
        await listen<PeerInfo[]>("ljruidrop://peers", (e) => setPeers(e.payload)),
      );
      unsubs.push(
        await listen<SecurityShieldStats>("ljruidrop://security-shield", (e) =>
          setShieldStats(e.payload),
        ),
      );
      unsubs.push(
        await listen<ClipboardHistoryItem[]>("ljruidrop://clipboard-history-updated", (e) =>
          setClipboardHistory(e.payload),
        ),
      );
      unsubs.push(
        await listen<GithubUpdateProgress>("ljruidrop://github-update-progress", (e) =>
          setGithubDownloadProgress(e.payload),
        ),
      );
      unsubs.push(
        await listen<GithubUpdateInfo>("ljruidrop://github-update-available", (e) =>
          setGithubUpdate(e.payload),
        ),
      );
      unsubs.push(
        await listen<{ peer_id: string; peer_name: string; pin: string }>(
          "ljruidrop://pairing-pin-display",
          (e) => setPinDisplay(e.payload),
        ),
      );
      unsubs.push(
        await listen<{ peer_id: string; peer_name: string }>(
          "ljruidrop://pairing-pin-required",
          (e) => {
            setPinError(null);
            setPinInput(e.payload);
          },
        ),
      );
      unsubs.push(
        await listen<{ peer_id: string; peer_name: string }>(
          "ljruidrop://peer-paired",
          (e) => {
          setPinDisplay(null);
          setPinInput(null);
          void invoke<TrustedPeer[]>("get_trusted_peers").then(setTrustedPeers).catch(() => {});
          showToast(`Đã ghép đôi tin cậy với ${e.payload.peer_name}`);
          },
        ),
      );
      unsubs.push(
        await listen<IncomingOfferEvent>("ljruidrop://incoming-offer", (e) => {
          if (focusModeRef.current) {
            setSuppressedOffers((prev) => [...prev, e.payload]);
            return;
          }
          setIncomingOffer(e.payload);
        }),
      );
      unsubs.push(
        await listen<TransferProgressEvent>("ljruidrop://transfer-progress", (e) => {
          const prog = e.payload;
          setTransfers((prev) => ({ ...prev, [prog.transfer_id]: prog }));
          setSpeedSeries((prev) => {
            const existing = prev[prog.transfer_id] ?? [];
            const next = [...existing, prog.speed_mbps].slice(-MAX_SPARKLINE_SAMPLES);
            return { ...prev, [prog.transfer_id]: next };
          });
          if (
            prog.direction === "receive" &&
            prog.status === "completed" &&
            soundEnabledRef.current
          ) {
            playNotificationSound();
          }
        }),
      );
      unsubs.push(
        await listen<ClipboardNotice>("ljruidrop://clipboard-received", (e) => {
          if (soundEnabledRef.current) playNotificationSound();
          const textBody = e.payload.full_text ?? (!e.payload.mime.startsWith("image/") ? e.payload.preview : null);
          if (textBody) {
            const ctx = detectSmartTextContext(textBody);
            if (ctx.url || ctx.otpOrToken || ctx.shortCommand || ctx.isCodeOrLong) {
              setReceivedNote({
                transfer_id: e.payload.transfer_id,
                peer_id: e.payload.peer_id,
                peer_name: `${e.payload.peer_name} (Clipboard)`,
                text: textBody,
                timestamp: Math.floor(Date.now() / 1000),
              });
            }
          }
          showToast(
            `Đã chép vào Clipboard từ ${e.payload.peer_name}: ${e.payload.preview}`,
          );
        }),
      );
      unsubs.push(
        await listen<QuickTextNotice>("ljruidrop://quick-text-received", (e) => {
          if (soundEnabledRef.current) playNotificationSound();
          setReceivedNote(e.payload);
          const msg: PeerChatMessage = {
            id: e.payload.transfer_id,
            peer_id: e.payload.peer_id,
            direction: "received",
            sender_name: e.payload.peer_name,
            text: e.payload.text,
            timestamp: e.payload.timestamp,
          };
          setChatByPeer((prev) => ({
            ...prev,
            [e.payload.peer_id]: [...(prev[e.payload.peer_id] ?? []), msg],
          }));
          if (!chatOpenRef.current || chatPeerIdRef.current !== e.payload.peer_id) {
            setUnreadChatByPeer((prev) => ({
              ...prev,
              [e.payload.peer_id]: (prev[e.payload.peer_id] ?? 0) + 1,
            }));
          }
          if (!focusModeRef.current) {
            showToast(`Nhận ghi chú mới từ ${e.payload.peer_name}`);
          }
        }),
      );
      unsubs.push(
        await listen<{ kind: "info" | "error"; text: string }>(
          "ljruidrop://hotkey-notice",
          (e) => {
            showToast(e.payload.text, e.payload.kind);
          },
        ),
      );
      unsubs.push(
        await listen<WebDropReceivedNotice>("ljruidrop://web-drop-received", (e) => {
          if (soundEnabledRef.current) playNotificationSound();
          showToast(`Web Drop: Đã nhận ${e.payload.file_name} từ điện thoại`);
        }),
      );
      unsubs.push(
        await listen<AppUpdateReadyEvent>("ljruidrop://app-update-ready", (e) => {
          if (soundEnabledRef.current) playNotificationSound();
          setPendingUpdate(e.payload);
        }),
      );
      unsubs.push(
        await listen<TransferHistoryItem[]>("ljruidrop://history-updated", (e) => {
          setHistory(e.payload);
          void invoke<IncompleteTransferInfo[]>("get_incomplete_transfers")
            .then(setIncompleteTransfers)
            .catch(() => {});
        }),
      );
      unsubs.push(
        await listen<AppSettings>("ljruidrop://settings-updated", (e) =>
          setSettings(e.payload),
        ),
      );
      unsubs.push(
        await listen<string[]>("ljruidrop://context-send", (e) => {
          setPendingContextPaths((prev) => [...prev, ...e.payload]);
          setActiveTab("transfer");
        }),
      );
      unsubs.push(
        await listen<boolean>("ljruidrop://firewall-status", (e) => {
          setFirewallReady(e.payload);
        }),
      );
      unsubs.push(
        await listen<{ pair_id: string; rel_path: string }>(
          "ljruidrop://sync-file-received",
          (e) => {
            if (!focusModeRef.current) {
              showToast(`Live Sync: Đã cập nhật ${e.payload.rel_path}`);
            }
          },
        ),
      );
      unsubs.push(
        await listen<SyncActivityLog[]>(
          "ljruidrop://sync-activity-updated",
          (e) => setSyncActivityLogs(e.payload),
        ),
      );

      const hitTestSidebarPeer = (pos: { x: number; y: number } | undefined): string | null => {
        if (!pos) return null;
        const dpr = window.devicePixelRatio || 1;
        const cssX = pos.x / dpr;
        const cssY = pos.y / dpr;
        for (const peer of peersRef.current) {
          if (!peer.online) continue;
          const el = peerCardRefs.current[peer.device_id];
          if (!el) continue;
          const rect = el.getBoundingClientRect();
          if (cssX >= rect.left && cssX <= rect.right && cssY >= rect.top && cssY <= rect.bottom) {
            return peer.device_id;
          }
        }
        return null;
      };

      // Native OS drag-drop (OS paths directly; never reads gigabyte files into JS RAM)
      const unlistenDrop = await getCurrentWebview().onDragDropEvent(async (event) => {
        if (event.payload.type === "over" || event.payload.type === "enter") {
          setIsDragging(true);
          setHoveredDropPeerId(hitTestSidebarPeer(event.payload.position));
        } else if (event.payload.type === "leave") {
          setIsDragging(false);
          setHoveredDropPeerId(null);
        } else if (event.payload.type === "drop") {
          setIsDragging(false);
          const directPeerId = hitTestSidebarPeer(event.payload.position);
          setHoveredDropPeerId(null);
          const droppedPaths = event.payload.paths;
          if (!droppedPaths || droppedPaths.length === 0) return;

          if (directPeerId) {
            const directPeer = peersRef.current.find((p) => p.device_id === directPeerId);
            if (directPeer) {
              showToast(`Đang gửi tới ${directPeer.alias || directPeer.device_name}`);
            }
            await triggerSendPaths([directPeerId], droppedPaths);
            return;
          }

          const targets = peersRef.current.filter(
            (p) => p.online && selectedPeerIdsRef.current.includes(p.device_id),
          );
          if (targets.length === 0) {
            showToast(
              "Hãy chọn ít nhất một thiết bị đang trực tuyến ở cột trái trước khi thả tệp.",
              "error",
            );
            return;
          }
          await triggerSendPaths(
            targets.map((p) => p.device_id),
            droppedPaths,
          );
        }
      });
      unsubs.push(unlistenDrop);
    })();

    return () => {
      unsubs.forEach((fn) => fn());
    };
  }, []);

  const activeTransfers = useMemo(
    () => Object.values(transfers).reverse(),
    [transfers],
  );

  const receivedNoteContext = useMemo(
    () => (receivedNote ? detectSmartTextContext(receivedNote.text) : null),
    [receivedNote],
  );

  function togglePeerSelection(peerId: string) {
    setSelectedPeerIds((prev) =>
      prev.includes(peerId) ? prev.filter((id) => id !== peerId) : [...prev, peerId],
    );
  }

  async function triggerSendPaths(peerIds: string[], paths: string[]) {
    if (paths.length === 0 || peerIds.length === 0) return;
    const results = await Promise.allSettled(
      peerIds.map((peerId) => invoke<string>("send_paths", { peerId, paths })),
    );
    const failed = results.filter((r): r is PromiseRejectedResult => r.status === "rejected");
    if (failed.length > 0 && failed.length === results.length) {
      showToast(`Gửi thất bại: ${String(failed[0].reason)}`, "error");
    } else if (failed.length > 0) {
      showToast(
        `Đã gửi tới ${results.length - failed.length}/${results.length} máy (${failed.length} lỗi)`,
        "error",
      );
    }
  }

  async function pickAndSend(directory: boolean) {
    if (selectedOnlinePeers.length === 0) {
      showToast("Vui lòng chọn ít nhất một thiết bị đang trực tuyến.", "error");
      return;
    }
    const chosen = await open({
      directory,
      multiple: !directory,
      title: directory ? "Chọn thư mục để gửi" : "Chọn tệp tin để gửi",
    });
    if (!chosen) return;
    const paths = Array.isArray(chosen) ? chosen : [chosen];
    await triggerSendPaths(
      selectedOnlinePeers.map((p) => p.device_id),
      paths,
    );
  }

  async function handleSendClipboard() {
    if (selectedOnlinePeers.length === 0) {
      showToast("Vui lòng chọn ít nhất một thiết bị đang trực tuyến.", "error");
      return;
    }
    const results = await Promise.allSettled(
      selectedOnlinePeers.map((peer) =>
        invoke<string>("send_clipboard", { peerId: peer.device_id }),
      ),
    );
    const okCount = results.filter((r) => r.status === "fulfilled").length;
    if (okCount === 0) {
      const firstErr = results[0] as PromiseRejectedResult;
      showToast(String(firstErr.reason), "error");
    } else {
      const targetLabel =
        selectedOnlinePeers.length === 1
          ? selectedOnlinePeers[0].device_name
          : `${okCount}/${selectedOnlinePeers.length} máy`;
      showToast(`Đã gửi Clipboard tới ${targetLabel}`);
    }
  }

  async function handleRestoreClipboardItem(id: string) {
    try {
      await invoke("restore_clipboard_history_item", { id });
      showToast("Đã chép mục Clipboard từ RAM vào hệ thống");
    } catch (err) {
      showToast(String(err), "error");
    }
  }

  async function handleResendClipboardItem(id: string) {
    if (selectedOnlinePeers.length === 0) {
      showToast("Vui lòng chọn ít nhất một thiết bị đang trực tuyến.", "error");
      return;
    }
    const results = await Promise.allSettled(
      selectedOnlinePeers.map((peer) =>
        invoke("resend_clipboard_history_item", { id, peerId: peer.device_id }),
      ),
    );
    const okCount = results.filter((r) => r.status === "fulfilled").length;
    if (okCount === 0) {
      const firstErr = results[0] as PromiseRejectedResult;
      showToast(String(firstErr.reason), "error");
    } else {
      const targetLabel =
        selectedOnlinePeers.length === 1
          ? selectedOnlinePeers[0].device_name
          : `${okCount}/${selectedOnlinePeers.length} máy`;
      showToast(`Đã gửi lại Clipboard tới ${targetLabel}`);
    }
  }

  async function handleClearClipboardHistory() {
    try {
      const empty = await invoke<ClipboardHistoryItem[]>("clear_clipboard_history");
      setClipboardHistory(empty);
      showToast("Đã xóa sạch bộ đệm Clipboard trên RAM");
    } catch (err) {
      showToast(String(err), "error");
    }
  }

  async function handleSendQuickNote() {
    const trimmed = quickNoteInput.trim();
    if (!trimmed || sendingNote) return;
    if (selectedOnlinePeers.length === 0) {
      showToast("Vui lòng chọn ít nhất một thiết bị đang trực tuyến.", "error");
      return;
    }
    setSendingNote(true);
    try {
      const results = await Promise.allSettled(
        selectedOnlinePeers.map((peer) =>
          invoke<string>("send_quick_text", {
            peerId: peer.device_id,
            text: trimmed,
          }),
        ),
      );
      const okCount = results.filter((r) => r.status === "fulfilled").length;
      if (okCount > 0) {
        const nowTs = Math.floor(Date.now() / 1000);
        setChatByPeer((prev) => {
          const next = { ...prev };
          selectedOnlinePeers.forEach((peer, idx) => {
            const res = results[idx];
            if (res?.status === "fulfilled") {
              next[peer.device_id] = [
                ...(next[peer.device_id] ?? []),
                {
                  id: res.value,
                  peer_id: peer.device_id,
                  direction: "sent",
                  sender_name: deviceInfo?.device_name ?? "Tôi",
                  text: trimmed,
                  timestamp: nowTs,
                },
              ];
            }
          });
          return next;
        });
        setQuickNoteInput("");
        const targetLabel =
          selectedOnlinePeers.length === 1
            ? selectedOnlinePeers[0].device_name
            : `${okCount}/${selectedOnlinePeers.length} máy`;
        showToast(`Đã gửi ghi chú tới ${targetLabel}`);
      } else {
        const firstErr = results[0] as PromiseRejectedResult;
        showToast(`Gửi ghi chú thất bại: ${String(firstErr.reason)}`, "error");
      }
    } finally {
      setSendingNote(false);
    }
  }

  function openPeerChat(peerId: string) {
    setChatPeerId(peerId);
    setUnreadChatByPeer((prev) => ({ ...prev, [peerId]: 0 }));
    setChatOpen(true);
  }

  async function handleSendPeerChat(peerId: string, text: string) {
    setSendingNote(true);
    try {
      const id = await invoke<string>("send_quick_text", { peerId, text });
      const msg: PeerChatMessage = {
        id,
        peer_id: peerId,
        direction: "sent",
        sender_name: deviceInfo?.device_name ?? "Tôi",
        text,
        timestamp: Math.floor(Date.now() / 1000),
      };
      setChatByPeer((prev) => ({
        ...prev,
        [peerId]: [...(prev[peerId] ?? []), msg],
      }));
    } catch (err) {
      showToast(`Gửi tin nhắn thất bại: ${String(err)}`, "error");
    } finally {
      setSendingNote(false);
    }
  }

  async function handleSendTextAsFile(peerId: string, fileName: string, content: string) {
    try {
      await invoke<string>("send_text_as_file", { peerId, fileName, content });
      showToast(`Đã đóng gói và gửi ${fileName}`);
    } catch (err) {
      showToast(`Gửi tệp đoạn mã thất bại: ${String(err)}`, "error");
    }
  }

  async function handleResendHistoryItem(item: TransferHistoryItem) {
    if (selectedOnlinePeers.length === 0) {
      showToast("Vui lòng chọn ít nhất một thiết bị đang trực tuyến ở cột trái.", "error");
      return;
    }
    if (item.quick_text) {
      const results = await Promise.allSettled(
        selectedOnlinePeers.map((peer) =>
          invoke<string>("send_quick_text", {
            peerId: peer.device_id,
            text: item.quick_text!,
          }),
        ),
      );
      const ok = results.filter((r) => r.status === "fulfilled").length;
      if (ok > 0) {
        showToast(`Đã gửi lại ghi chú sang ${ok} máy`);
      } else {
        showToast("Gửi lại ghi chú thất bại", "error");
      }
      return;
    }
    if (item.saved_paths.length > 0) {
      await triggerSendPaths(
        selectedOnlinePeers.map((p) => p.device_id),
        item.saved_paths,
      );
    }
  }

  async function handleApplyConfigProfile(profileId: string) {
    try {
      const saved = await invoke<AppSettings>("apply_config_profile", { profileId });
      setSettings(saved);
      const profName =
        saved.config_profiles.find((p) => p.id === profileId)?.name ?? "hồ sơ";
      showToast(`Đã chuyển sang hồ sơ "${profName}"`);
    } catch (err) {
      showToast(`Không thể áp dụng hồ sơ: ${String(err)}`, "error");
    }
  }

  async function handleExportDiagnosticBundle(savePath?: string): Promise<DiagnosticBundleReport> {
    const report = await invoke<DiagnosticBundleReport>("export_diagnostic_bundle", {
      savePath: savePath ?? null,
    });
    showToast(`Đã xuất báo cáo chẩn đoán ẩn danh`);
    return report;
  }

  async function handleCopyReceivedNote() {
    if (!receivedNote) return;
    try {
      await navigator.clipboard.writeText(receivedNote.text);
      setCopiedNote(true);
      showToast("Đã copy ghi chú vào Clipboard");
      setTimeout(() => setCopiedNote(false), 1800);
    } catch {
      showToast("Không thể copy ghi chú", "error");
    }
  }

  async function handleOpenExternalUrl(url: string) {
    try {
      await invoke("open_external_url", { url });
    } catch (err) {
      showToast(`Không thể mở liên kết: ${String(err)}`, "error");
    }
  }

  async function handleRequestPairing(peer: PeerInfo) {
    try {
      await invoke("request_pairing", { peerId: peer.device_id });
    } catch (err) {
      showToast(`Không thể gửi yêu cầu ghép đôi: ${String(err)}`, "error");
    }
  }

  async function handleTrustPeerDirect(peer: PeerInfo) {
    try {
      await invoke("trust_peer_direct", { peerId: peer.device_id });
      const list = await invoke<TrustedPeer[]>("get_trusted_peers");
      setTrustedPeers(list);
      showToast(`Đã ghim khóa Ed25519 của ${peer.device_name}`);
    } catch (err) {
      showToast(`Ghim tin cậy thất bại: ${String(err)}`, "error");
    }
  }

  async function handleRemoveTrustedPeer(deviceId: string) {
    try {
      const list = await invoke<TrustedPeer[]>("remove_trusted_peer", { deviceId });
      setTrustedPeers(list);
      showToast("Đã gỡ khóa Ed25519 khỏi danh sách tin cậy");
    } catch (err) {
      showToast(`Không thể gỡ khóa: ${String(err)}`, "error");
    }
  }

  async function handleUpdateTrustedPeerRules(
    deviceId: string,
    alias: string | null,
    customDownloadDir: string | null,
    autoAcceptOverride: boolean | null,
    pinned: boolean,
  ) {
    try {
      const list = await invoke<TrustedPeer[]>("update_trusted_peer_rules", {
        deviceId,
        alias,
        customDownloadDir,
        autoAcceptOverride,
        pinned,
      });
      setTrustedPeers(list);
      showToast("Đã lưu quy tắc riêng cho thiết bị");
    } catch (err) {
      showToast(`Không thể lưu quy tắc: ${String(err)}`, "error");
    }
  }

  async function handleTriggerFolderSync(pairId?: string) {
    try {
      const count = await invoke<number>("trigger_folder_sync_now", { pairId: pairId ?? null });
      showToast(
        count > 0
          ? `Live Sync: Đang đẩy ${count} tệp thay đổi...`
          : "Thư mục đã đồng bộ mới nhất",
      );
    } catch (err) {
      showToast(`Lỗi đồng bộ thư mục: ${String(err)}`, "error");
    }
  }

  async function handleRunLanBenchmark(
    peerId: string,
    sizeMb: number,
  ): Promise<LanBenchmarkReport> {
    const report = await invoke<LanBenchmarkReport>("run_lan_benchmark", {
      peerId,
      sizeMb,
    });
    const streams = await invoke<number>("get_adaptive_streams").catch(() => adaptiveStreams);
    setAdaptiveStreams(streams);
    return report;
  }

  async function handleRefreshSyncLogs() {
    try {
      const logs = await invoke<SyncActivityLog[]>("get_sync_activity_logs");
      setSyncActivityLogs(logs);
    } catch {}
  }

  async function handleToggleFocusMode() {
    if (!settings) return;
    const next = { ...settings, focus_mode: !settings.focus_mode };
    await handleUpdateSettings(next);
  }

  async function handleStartRegionSnip() {
    try {
      await invoke("start_region_snip");
    } catch (err) {
      showToast(`Không thể mở trình cắt màn hình: ${String(err)}`, "error");
    }
  }

  async function handleDiscardIncomplete(checkpointPath: string) {
    try {
      const next = await invoke<IncompleteTransferInfo[]>("discard_incomplete_transfer", {
        checkpointPath,
      });
      setIncompleteTransfers(next);
      showToast("Đã xóa tệp tải dở (.ljruipart)");
    } catch (err) {
      showToast(`Không thể xóa tệp tạm: ${String(err)}`, "error");
    }
  }

  async function handleConfirmPairing(pin: string) {
    if (!pinInput) return;
    setPinBusy(true);
    setPinError(null);
    try {
      await invoke("confirm_pairing", { peerId: pinInput.peer_id, pin });
      setPinInput(null);
    } catch (err) {
      setPinError(String(err));
    } finally {
      setPinBusy(false);
    }
  }

  async function handleRespondOffer(accept: boolean, skippedIndices: number[] = []) {
    if (!incomingOffer) return;
    await invoke("respond_to_offer", {
      transferId: incomingOffer.transfer_id,
      accept,
      skippedFileIndices: skippedIndices,
    });
    setIncomingOffer(null);
  }

  async function handlePauseTransfer(transferId: string) {
    await invoke("pause_transfer", { transferId });
  }

  async function handleResumeTransfer(transferId: string) {
    await invoke("resume_transfer", { transferId });
  }

  async function handleCancelTransfer(transferId: string) {
    await invoke("cancel_transfer", { transferId });
  }

  async function handleUpdateSettings(next: AppSettings) {
    try {
      const saved = await invoke<AppSettings>("update_settings", { settings: next });
      setSettings(saved);
      showToast("Đã lưu cài đặt");
    } catch (err) {
      showToast(`Lỗi lưu cài đặt: ${String(err)}`, "error");
    }
  }

  async function handleOpenFolder(path?: string) {
    try {
      await invoke("open_download_folder", { path: path ?? null });
    } catch (err) {
      showToast(String(err), "error");
    }
  }

  async function handleOpenFile(path: string) {
    try {
      await invoke("open_file", { path });
    } catch (err) {
      showToast(`Không thể mở tệp: ${String(err)}`, "error");
    }
  }

  async function handleClearHistory() {
    try {
      const empty = await invoke<TransferHistoryItem[]>("clear_transfer_history");
      setHistory(empty);
      showToast("Đã xóa sạch lịch sử truyền dữ liệu");
    } catch (err) {
      showToast(`Lỗi xóa lịch sử: ${String(err)}`, "error");
    }
  }

  async function handleCheckGithubUpdate() {
    if (checkingGithubUpdate) return;
    setCheckingGithubUpdate(true);
    try {
      const info = await invoke<GithubUpdateInfo>("check_github_update");
      setGithubUpdate(info);
      if (info.has_update) {
        showToast(`Tìm thấy bản cập nhật mới v${info.latest_version} trên GitHub Releases`);
      } else {
        showToast(`Bạn đang dùng phiên bản mới nhất (v${info.current_version})`);
      }
    } catch (err) {
      showToast(`Không thể kiểm tra cập nhật: ${String(err)}`, "error");
    } finally {
      setCheckingGithubUpdate(false);
    }
  }

  async function handleDownloadGithubUpdate() {
    if (!githubUpdate?.download_url || downloadingGithubUpdate || applyingUpdate) return;
    setDownloadingGithubUpdate(true);
    setGithubDownloadProgress({ downloaded: 0, total: githubUpdate.asset_size ?? 0, percent: 0 });
    try {
      const ready = await invoke<AppUpdateReadyEvent>("download_github_update", {
        downloadUrl: githubUpdate.download_url,
        assetName: githubUpdate.asset_name,
        expectedSha256: githubUpdate.expected_sha256,
        version: githubUpdate.latest_version,
      });
      setApplyingUpdate(true);
      showToast(`Đã xác thực SHA-256 v${ready.version} — đang áp dụng bản cập nhật...`);
      await invoke("apply_staged_update", { stagedPath: ready.staged_path });
      if (!ready.staged_path.toLowerCase().endsWith(".exe")) {
        setApplyingUpdate(false);
        showToast(`Đã mở gói cài đặt v${ready.version}`);
      }
    } catch (err) {
      setApplyingUpdate(false);
      showToast(`Tải cập nhật thất bại: ${String(err)}`, "error");
    } finally {
      setDownloadingGithubUpdate(false);
    }
  }

  async function handlePushSelfUpdate() {
    if (selectedOnlinePeers.length === 0 || pushingUpdate) return;
    setPushingUpdate(true);
    try {
      const results = await Promise.allSettled(
        selectedOnlinePeers.map((peer) =>
          invoke<string>("push_self_update", { peerId: peer.device_id }),
        ),
      );
      const okCount = results.filter((r) => r.status === "fulfilled").length;
      if (okCount > 0) {
        const targetLabel =
          selectedOnlinePeers.length === 1
            ? selectedOnlinePeers[0].device_name
            : `${okCount}/${selectedOnlinePeers.length} máy`;
        showToast(`Đã gửi bản cập nhật v${appVersion} sang ${targetLabel}`);
      } else {
        const firstErr = results[0] as PromiseRejectedResult;
        showToast(`Đẩy cập nhật thất bại: ${String(firstErr.reason)}`, "error");
      }
    } finally {
      setPushingUpdate(false);
    }
  }

  async function handleApplyUpdate() {
    if (!pendingUpdate || applyingUpdate) return;
    setApplyingUpdate(true);
    try {
      await invoke("apply_staged_update", { stagedPath: pendingUpdate.staged_path });
    } catch (err) {
      setApplyingUpdate(false);
      showToast(`Không thể áp dụng bản cập nhật: ${String(err)}`, "error");
    }
  }

  async function handleCopyLocalIp(ip: string) {
    try {
      await navigator.clipboard.writeText(ip);
      setCopiedIp(true);
      showToast(`Đã copy IP LAN: ${ip}`);
      setTimeout(() => setCopiedIp(false), 1800);
    } catch {
      showToast("Không thể copy IP vào Clipboard", "error");
    }
  }

  async function handleRescanPeers() {
    setRescanning(true);
    try {
      await invoke("rescan_peers");
      const [ips, list, link] = await Promise.all([
        invoke<string[]>("get_local_ips"),
        invoke<PeerInfo[]>("get_peers"),
        invoke<LanLinkInfo | null>("get_lan_link_info").catch(() => null),
      ]);
      setLocalIps(ips);
      setPeers(list);
      if (link) {
        setLanLinkInfo(link);
        const streams = await invoke<number>("get_adaptive_streams").catch(() => adaptiveStreams);
        setAdaptiveStreams(streams);
      }
    } catch (err) {
      showToast(`Lỗi quét lại mạng LAN: ${String(err)}`, "error");
    } finally {
      setTimeout(() => setRescanning(false), 500);
    }
  }

  async function handleConnectDirectIp() {
    const trimmed = directIp.trim();
    if (!trimmed || connectingIp) return;
    setConnectingIp(true);
    try {
      const peer = await invoke<PeerInfo>("connect_direct_ip", { ip: trimmed });
      setDirectIp("");
      setSelectedPeerIds((prev) =>
        prev.includes(peer.device_id) ? prev : [...prev, peer.device_id],
      );
      showToast(`Đã kết nối tới ${peer.device_name} (${peer.ip})`);
    } catch (err) {
      showToast(`Kết nối IP thất bại: ${String(err)}`, "error");
    } finally {
      setConnectingIp(false);
    }
  }

  async function handleEnsureFirewall() {
    if (firewallBusy) return;
    setFirewallBusy(true);
    try {
      const ready = await invoke<boolean>("ensure_firewall");
      setFirewallReady(ready);
      if (ready) {
        showToast("Đã mở Windows Firewall cho cả mạng Public & Private (47821/47822/47823)");
      } else {
        showToast("Windows Firewall chưa được mở (đã hủy UAC)", "error");
      }
    } catch (err) {
      showToast(`Lỗi mở Firewall: ${String(err)}`, "error");
    } finally {
      setFirewallBusy(false);
    }
  }

  const shieldTooltip = `Khiên bảo mật: ${shieldStats.total_blocked} gói bị chặn (UDP sai HMAC/cũ: ${shieldStats.dropped_udp}, TCP sai PSK: ${shieldStats.rejected_tcp})${
    shieldStats.last_blocked_ip ? ` • Gần nhất: ${shieldStats.last_blocked_ip}` : ""
  }`;

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[#060911] text-slate-100">
      {/* Custom Obsidian Precision Frameless Titlebar */}
      <div
        data-tauri-drag-region
        className="flex h-10 shrink-0 items-center justify-between border-b border-slate-800/80 bg-[#05080F]/95 pr-1 pl-3.5"
      >
        <div data-tauri-drag-region className="flex items-center gap-2.5">
          <img
            src="/logo-ljruidrop.png"
            alt="LjruiDrop"
            className="h-5 w-5 rounded-md object-cover ring-1 ring-cyan-400/40"
          />
          <span
            data-tauri-drag-region
            className="text-xs font-bold tracking-tight text-white"
          >
            LjruiDrop
          </span>
          <span className="rounded bg-cyan-500/12 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-cyan-300">
            v{appVersion}
          </span>
          <span className="hidden items-center gap-1 rounded-full border border-emerald-500/20 bg-emerald-500/10 px-2 py-0.5 text-[10px] font-medium text-emerald-300 sm:inline-flex">
            <ShieldCheck className="h-3 w-3" />
            E2EE • 1GB Rekey
          </span>
        </div>

        {/* Center/Right Live Telemetry Pills + Window Controls */}
        <div className="flex items-center gap-1.5">
          {/* Quick Command Palette Trigger (Ctrl+K) */}
          <button
            type="button"
            onClick={() => setShowCommandPalette(true)}
            title="Bảng lệnh nhanh (Ctrl+K)"
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-full border border-slate-800 bg-slate-900/90 px-2.5 py-0.5 text-[10px] font-medium text-slate-300 transition hover:border-cyan-500/40 hover:text-cyan-200"
          >
            <Search className="h-3 w-3 text-[#00D4FF]" />
            <span className="hidden sm:inline">Tìm nhanh</span>
            <kbd className="rounded bg-slate-800 px-1 font-mono text-[9px] text-slate-400">
              Ctrl+K
            </kbd>
          </button>

          {/* Focus / Quiet Mode Toggle */}
          <button
            type="button"
            onClick={() => void handleToggleFocusMode()}
            title="Chế độ Tập trung: tắt popup & âm thanh khi thuyết trình"
            className={`inline-flex cursor-pointer items-center gap-1 rounded-full border px-2.5 py-0.5 text-[10px] font-medium transition ${
              settings?.focus_mode
                ? "border-amber-500/45 bg-amber-500/15 text-amber-200"
                : "border-slate-800 bg-slate-900/80 text-slate-400 hover:text-slate-200"
            }`}
          >
            {settings?.focus_mode ? (
              <BellOff className="h-3 w-3 text-amber-300" />
            ) : (
              <Bell className="h-3 w-3 text-slate-400" />
            )}
            <span className="hidden md:inline">
              {settings?.focus_mode ? "Tập trung: Bật" : "Tập trung"}
            </span>
          </button>

          {suppressedOffers.length > 0 && !incomingOffer && (
            <button
              type="button"
              onClick={() => {
                const [first, ...rest] = suppressedOffers;
                setSuppressedOffers(rest);
                setIncomingOffer(first);
              }}
              className="cursor-pointer rounded-full border border-cyan-500/40 bg-cyan-500/15 px-2.5 py-0.5 text-[10px] font-semibold text-cyan-200 hover:bg-cyan-500/25"
            >
              Chờ nhận ({suppressedOffers.length})
            </button>
          )}

          {/* Security Shield Counter */}
          <div
            title={shieldTooltip}
            className={`hidden items-center gap-1 rounded-full border px-2 py-0.5 text-[10px] font-medium tabular-nums md:inline-flex ${
              shieldStats.total_blocked > 0
                ? "border-amber-500/35 bg-amber-500/12 text-amber-300"
                : "border-slate-800 bg-slate-900/80 text-slate-400"
            }`}
          >
            <Shield className="h-3 w-3 text-[#00D4FF]" />
            Khiên: {shieldStats.total_blocked} chặn
          </div>

          {/* LAN Link Speed Hint Pill */}
          {lanLinkInfo && (
            <div
              title={`${lanLinkInfo.adapter_description} — ${lanLinkInfo.hint}`}
              className={`hidden items-center gap-1 rounded-full border px-2 py-0.5 text-[10px] font-medium tabular-nums lg:inline-flex ${
                lanLinkInfo.tier === "slow"
                  ? "border-amber-500/35 bg-amber-500/12 text-amber-300"
                  : "border-cyan-500/25 bg-cyan-500/10 text-cyan-200"
              }`}
            >
              {lanLinkInfo.is_wifi ? (
                <Wifi className="h-3 w-3 text-[#00D4FF]" />
              ) : (
                <Zap className="h-3 w-3 text-[#00D4FF]" />
              )}
              {lanLinkInfo.link_speed_mbps >= 1000
                ? `${(lanLinkInfo.link_speed_mbps / 1000).toFixed(1)} Gbps`
                : `${lanLinkInfo.link_speed_mbps} Mbps`}{" "}
              • ~{lanLinkInfo.theoretical_max_mb_s.toFixed(0)} MB/s
            </div>
          )}

          {/* Update Available Pill */}
          {githubUpdate?.has_update && (
            <button
              type="button"
              onClick={() => setActiveTab("settings")}
              className="cursor-pointer rounded-full bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-2.5 py-0.5 text-[10px] font-bold text-slate-950 transition hover:brightness-110"
            >
              {applyingUpdate
                ? "Đang cài đặt..."
                : downloadingGithubUpdate && githubDownloadProgress
                  ? `Đang tải ${githubDownloadProgress.percent.toFixed(0)}%`
                  : `Cập nhật v${githubUpdate.latest_version}`}
            </button>
          )}

          {/* Native Window Controls */}
          <div className="ml-1 flex items-center">
            <button
              type="button"
              onClick={() => void getCurrentWindow().minimize()}
              title="Thu nhỏ"
              className="flex h-8 w-9 cursor-pointer items-center justify-center rounded-md text-slate-400 transition hover:bg-slate-800 hover:text-white"
            >
              <Minus className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={() => void getCurrentWindow().toggleMaximize()}
              title={isMaximized ? "Khôi phục kích thước" : "Phóng to"}
              className="flex h-8 w-9 cursor-pointer items-center justify-center rounded-md text-slate-400 transition hover:bg-slate-800 hover:text-white"
            >
              {isMaximized ? (
                <Minimize2 className="h-3.5 w-3.5" />
              ) : (
                <Maximize2 className="h-3.5 w-3.5" />
              )}
            </button>
            <button
              type="button"
              onClick={() => void getCurrentWindow().hide()}
              title="Ẩn xuống System Tray"
              className="flex h-8 w-9 cursor-pointer items-center justify-center rounded-md text-slate-400 transition hover:bg-rose-500/80 hover:text-white"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </div>

      {/* Main Split Body */}
      <div className="flex min-h-0 flex-1 flex-col overflow-hidden md:flex-row">
        {/* Left Sidebar: Obsidian Device Radar & LAN Peers */}
        <aside className="flex w-full shrink-0 flex-col border-b border-slate-800/80 bg-[#080C17]/95 p-3.5 md:w-76 md:border-r md:border-b-0">
          {/* This machine info */}
          {deviceInfo && (
            <div className="obsidian-surface mb-3 rounded-xl px-3 py-2.5 text-xs">
              <div className="flex items-center justify-between gap-2">
                <p className="text-[10px] font-semibold tracking-wider text-slate-500 uppercase">
                  Thiết bị này
                </p>
                <span className="font-mono text-[10px] text-slate-500">
                  TCP :{deviceInfo.tcp_port}
                </span>
              </div>
              <p className="mt-0.5 truncate font-semibold text-white">{deviceInfo.device_name}</p>
              <div className="mt-1.5 flex items-center justify-between gap-2 rounded-lg border border-slate-800/90 bg-[#060911] px-2 py-1">
                <div className="min-w-0">
                  <span className="text-[10px] text-slate-500">IP LAN: </span>
                  <span className="font-mono text-[11px] font-semibold text-cyan-300">
                    {localIps[0] ?? "Chưa có IP"}
                  </span>
                </div>
                {localIps[0] && (
                  <button
                    type="button"
                    onClick={() => handleCopyLocalIp(localIps[0])}
                    title="Copy địa chỉ IP LAN"
                    className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-md bg-cyan-500/15 px-1.5 py-0.5 text-[10px] font-medium text-cyan-300 transition hover:bg-cyan-500/25"
                  >
                    {copiedIp ? <Check className="h-3 w-3" /> : <Copy className="h-3 w-3" />}
                    {copiedIp ? "Đã copy" : "Copy"}
                  </button>
                )}
              </div>
              {lanLinkInfo && (
                <p
                  className={`mt-1.5 truncate text-[10px] ${
                    lanLinkInfo.tier === "slow" ? "text-amber-300" : "text-slate-400"
                  }`}
                  title={lanLinkInfo.hint}
                >
                  {lanLinkInfo.hint}
                </p>
              )}
            </div>
          )}

          {/* Firewall quick warning if UAC was skipped */}
          {firewallReady === false && (
            <button
              type="button"
              disabled={firewallBusy}
              onClick={handleEnsureFirewall}
              className="mb-3 flex w-full cursor-pointer items-center justify-between gap-2 rounded-xl border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-left text-[11px] text-amber-200 transition hover:bg-amber-500/20 disabled:opacity-60"
            >
              <span className="flex items-center gap-1.5 font-medium">
                <ShieldAlert className="h-3.5 w-3.5 shrink-0 text-amber-400" />
                Firewall chưa mở
              </span>
              <span className="shrink-0 font-semibold text-amber-300 underline">
                {firewallBusy ? "Đang mở..." : "Mở ngay"}
              </span>
            </button>
          )}

          {/* LAN Devices Header with live Radar Indicator */}
          <div className="mb-2 flex items-center justify-between px-1">
            <span className="flex items-center gap-2 text-xs font-semibold tracking-wider text-slate-400 uppercase">
              <span className="relative flex h-4 w-4 items-center justify-center">
                <span className="radar-sweep absolute inset-0 rounded-full" />
                <span className="relative h-1.5 w-1.5 rounded-full bg-[#00D4FF]" />
              </span>
              LAN Radar ({peers.filter((p) => p.online).length})
            </span>
            <button
              type="button"
              onClick={handleRescanPeers}
              title="Quét lại thiết bị trên tất cả card mạng LAN"
              className="inline-flex cursor-pointer items-center gap-1 rounded-lg px-2 py-1 text-[11px] font-medium text-cyan-300 transition hover:bg-cyan-500/15"
            >
              <RefreshCw className={`h-3 w-3 ${rescanning ? "animate-spin" : ""}`} />
              Quét lại
            </button>
          </div>

          {peers.filter((p) => p.online).length >= 2 && (
            <div className="mb-2 flex items-center justify-between gap-2 rounded-lg border border-slate-800/80 bg-[#060911]/70 px-2.5 py-1.5 text-[11px]">
              <span className="font-medium text-cyan-300">
                Đã chọn {selectedOnlinePeers.length} máy
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() =>
                    setSelectedPeerIds(
                      peers.filter((p) => p.online).map((p) => p.device_id),
                    )
                  }
                  className="cursor-pointer font-medium text-slate-300 hover:text-cyan-300"
                >
                  Chọn tất cả
                </button>
                <span className="text-slate-600">•</span>
                <button
                  type="button"
                  onClick={() => setSelectedPeerIds([])}
                  className="cursor-pointer font-medium text-slate-400 hover:text-rose-300"
                >
                  Bỏ chọn
                </button>
              </div>
            </div>
          )}

          <div className="flex-1 space-y-2 overflow-y-auto pr-0.5">
            {peers.length === 0 ? (
              <div className="flex flex-col items-center rounded-xl border border-dashed border-slate-800/90 bg-[#060911]/60 p-5 text-center text-xs text-slate-500">
                <div className="relative mb-3 flex h-12 w-12 items-center justify-center">
                  <span className="radar-ring absolute inset-0 rounded-full border border-[#00D4FF]/50" />
                  <span className="radar-sweep absolute inset-0 rounded-full border border-cyan-500/25" />
                  <span className="relative h-2 w-2 rounded-full bg-[#00D4FF] shadow-[0_0_12px_#00D4FF]" />
                </div>
                <p className="font-medium text-slate-300">Đang quét mạng LAN nội bộ...</p>
                <p className="mt-1 text-[11px] text-slate-500">
                  Mở LjruiDrop trên máy còn lại cùng mạng Wi-Fi/LAN (UDP 47821).
                </p>
              </div>
            ) : (
              peers.map((peer) => {
                const selected = selectedPeerIds.includes(peer.device_id);
                const isDropTarget = hoveredDropPeerId === peer.device_id;
                const unreadChat = unreadChatByPeer[peer.device_id] ?? 0;
                return (
                  <div
                    key={peer.device_id}
                    ref={(el) => {
                      peerCardRefs.current[peer.device_id] = el;
                    }}
                    onClick={() => togglePeerSelection(peer.device_id)}
                    onDragOver={(e) => {
                      if (!peer.online) return;
                      e.preventDefault();
                      setHoveredDropPeerId(peer.device_id);
                    }}
                    onDragLeave={() => {
                      if (hoveredDropPeerId === peer.device_id) {
                        setHoveredDropPeerId(null);
                      }
                    }}
                    onDrop={(e) => {
                      e.preventDefault();
                      setHoveredDropPeerId(null);
                    }}
                    className={`cursor-pointer rounded-xl border p-3 transition ${
                      isDropTarget
                        ? "border-emerald-400 bg-emerald-500/15 shadow-[0_0_24px_rgba(16,185,129,0.25)]"
                        : selected
                          ? "border-[#00D4FF]/60 bg-cyan-500/10 shadow-[0_0_20px_rgba(0,212,255,0.12)]"
                          : "border-slate-800/80 bg-[#0B101D]/80 hover:border-slate-700"
                    }`}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex min-w-0 items-center gap-2.5">
                        <input
                          type="checkbox"
                          checked={selected}
                          onChange={() => {}}
                          aria-label={`Chọn ${peer.device_name}`}
                          className="h-3.5 w-3.5 shrink-0 cursor-pointer accent-[#00D4FF]"
                        />
                        <div className="relative flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-slate-800/90 text-cyan-300">
                          <Laptop className="h-4 w-4" />
                          <span
                            className={`absolute -right-0.5 -bottom-0.5 h-2.5 w-2.5 rounded-full ring-2 ring-[#0B101D] ${
                              peer.online ? "bg-emerald-400" : "bg-slate-500"
                            }`}
                          />
                        </div>
                        <div className="min-w-0">
                          <div className="flex items-center gap-1">
                            {peer.pinned && (
                              <Pin className="h-3 w-3 shrink-0 text-[#00D4FF]" />
                            )}
                            <p className="truncate text-sm font-semibold text-white">
                              {peer.alias || peer.device_name}
                            </p>
                          </div>
                          <p className="font-mono text-[11px] text-slate-400">
                            {isDropTarget
                              ? "Thả để gửi ngay tới máy này!"
                              : `${peer.ip}:${peer.tcp_port}`}
                          </p>
                        </div>
                      </div>

                      <div className="flex shrink-0 items-center gap-1">
                        {peer.online && (
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              openPeerChat(peer.device_id);
                            }}
                            title="Mở hộp thoại Chat E2EE"
                            className="relative cursor-pointer rounded-lg bg-slate-800/90 p-1.5 text-violet-300 transition hover:bg-violet-500/20 hover:text-violet-200"
                          >
                            <MessageSquareText className="h-3.5 w-3.5" />
                            {unreadChat > 0 && (
                              <span className="absolute -top-1 -right-1 flex h-3.5 min-w-[14px] items-center justify-center rounded-full bg-rose-500 px-1 text-[9px] font-bold text-white">
                                {unreadChat}
                              </span>
                            )}
                          </button>
                        )}
                        {!peer.is_trusted && (
                          <>
                            {settings?.strict_tofu && (
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  void handleTrustPeerDirect(peer);
                                }}
                                title="Ghim khóa Ed25519 trực tiếp"
                                className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-emerald-500/20 px-2 py-1 text-[11px] font-medium text-emerald-300 transition hover:bg-emerald-500/30"
                              >
                                <Pin className="h-3 w-3" />
                                Ghim
                              </button>
                            )}
                            <button
                              type="button"
                              onClick={(e) => {
                                e.stopPropagation();
                                handleRequestPairing(peer);
                              }}
                              className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-[#2563EB] px-2 py-1 text-[11px] font-medium text-white transition hover:bg-blue-500"
                            >
                              <Link2 className="h-3 w-3" />
                              Ghép đôi
                            </button>
                          </>
                        )}
                      </div>
                    </div>
                    {peer.is_trusted && (
                      <div className="mt-2 inline-flex items-center gap-1 rounded-full bg-emerald-500/12 px-2 py-0.5 text-[10px] font-medium text-emerald-300">
                        <ShieldCheck className="h-3 w-3 shrink-0" />
                        {settings?.strict_tofu
                          ? "Tin cậy (Ed25519)"
                          : "Tự kết nối • PSK + AES-256-GCM"}
                      </div>
                    )}
                  </div>
                );
              })
            )}
          </div>

          {/* Direct IP Quick Connect */}
          <form
            onSubmit={(e) => {
              e.preventDefault();
              handleConnectDirectIp();
            }}
            className="obsidian-surface mt-3 rounded-xl p-2.5"
          >
            <p className="mb-1.5 text-[10px] font-semibold tracking-wider text-slate-400 uppercase">
              Kết nối nhanh bằng IP
            </p>
            <div className="flex items-center gap-1.5">
              <input
                type="text"
                value={directIp}
                onChange={(e) => setDirectIp(e.target.value)}
                placeholder="vd 192.168.1.15"
                disabled={connectingIp}
                className="min-w-0 flex-1 rounded-lg border border-slate-700/80 bg-[#060911] px-2.5 py-1.5 font-mono text-[11px] text-slate-100 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none"
              />
              <button
                type="submit"
                disabled={connectingIp || !directIp.trim()}
                title="Kết nối trực tiếp qua TCP PSK"
                className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-lg bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-2.5 py-1.5 text-[11px] font-semibold text-slate-950 transition hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40"
              >
                <Plug className="h-3 w-3" />
                {connectingIp ? "..." : "Nối"}
              </button>
            </div>
          </form>

          {/* Subtle Author Copyright Footer */}
          <div className="mt-2.5 flex items-center justify-between px-1 text-[10px] text-slate-500">
            <span>© 2026 Ly Minh Khang</span>
            <button
              type="button"
              onClick={() => handleOpenExternalUrl("https://github.com/minhkhang-ly/ljrui-drop")}
              className="cursor-pointer text-slate-400 transition hover:text-cyan-300"
            >
              MIT • GitHub
            </button>
          </div>
        </aside>

        {/* Right Workspace */}
        <main className="flex min-w-0 flex-1 flex-col overflow-hidden p-4 sm:p-5">
          {/* Top Nav Tabs + Web Drop QR Button */}
          <header className="mb-4 flex flex-wrap items-center justify-between gap-2.5">
            <nav className="inline-flex rounded-xl border border-slate-800/90 bg-[#0B101D]/90 p-1">
              <TabButton
                active={activeTab === "transfer"}
                icon={<Send className="h-3.5 w-3.5" />}
                label="Truyền tệp"
                onClick={() => setActiveTab("transfer")}
              />
              <TabButton
                active={activeTab === "clipboard"}
                icon={<Clipboard className="h-3.5 w-3.5" />}
                label={`Clipboard (${clipboardHistory.length})`}
                onClick={() => setActiveTab("clipboard")}
              />
              <TabButton
                active={activeTab === "history"}
                icon={<History className="h-3.5 w-3.5" />}
                label={`Lịch sử (${history.length})`}
                onClick={() => setActiveTab("history")}
              />
              <TabButton
                active={activeTab === "settings"}
                icon={<Settings className="h-3.5 w-3.5" />}
                label="Cài đặt"
                onClick={() => setActiveTab("settings")}
              />
            </nav>

            <div className="flex items-center gap-2">
              {settings?.hot_drop_enabled && (
                <button
                  type="button"
                  onClick={() => handleOpenFolder(settings.hot_drop_dir)}
                  title={`Hot Drop đang theo dõi: ${settings.hot_drop_dir}`}
                  className="hidden cursor-pointer items-center gap-1.5 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-2.5 py-1.5 text-[11px] font-medium text-emerald-300 transition hover:bg-emerald-500/20 xl:inline-flex"
                >
                  <FolderSync className="h-3.5 w-3.5" />
                  Hot Drop Bật
                </button>
              )}
              <button
                type="button"
                onClick={() => setShowWebDrop(true)}
                className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl border border-cyan-500/35 bg-cyan-500/12 px-3 py-1.5 text-xs font-semibold text-cyan-200 transition hover:bg-cyan-500/22"
              >
                <QrCode className="h-3.5 w-3.5 text-[#00D4FF]" />
                Web Drop QR
              </button>
            </div>
          </header>

          {/* Main Content Area */}
          <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
            {activeTab === "transfer" && (
              <div className="flex min-h-0 flex-1 flex-col gap-3.5">
                {/* Context-menu --send queue banner */}
                {pendingContextPaths.length > 0 && (
                  <div className="flex items-center justify-between gap-3 rounded-xl border border-cyan-500/40 bg-cyan-500/10 px-4 py-3 text-xs">
                    <div className="min-w-0">
                      <p className="font-semibold text-cyan-200">
                        Sẵn sàng gửi {pendingContextPaths.length} mục từ Windows Explorer
                      </p>
                      <p className="truncate text-slate-300">{pendingContextPaths[0]}</p>
                    </div>
                    <div className="flex shrink-0 gap-2">
                      <button
                        disabled={selectedOnlinePeers.length === 0}
                        onClick={async () => {
                          if (selectedOnlinePeers.length === 0) return;
                          const batch = [...pendingContextPaths];
                          setPendingContextPaths([]);
                          await triggerSendPaths(
                            selectedOnlinePeers.map((p) => p.device_id),
                            batch,
                          );
                        }}
                        className="cursor-pointer rounded-lg bg-[#00D4FF] px-3 py-1.5 font-semibold text-slate-950 disabled:opacity-40"
                      >
                        Gửi ngay
                      </button>
                      <button
                        onClick={() => setPendingContextPaths([])}
                        className="cursor-pointer rounded-lg bg-slate-800 px-2.5 py-1.5 text-slate-300"
                      >
                        Hủy
                      </button>
                    </div>
                  </div>
                )}

                {/* Obsidian Precision Drag & Drop Zone with Radar / Drop Glow */}
                <div
                  className={`glass-panel relative flex flex-col items-center justify-center overflow-hidden rounded-2xl border-2 border-dashed p-5 text-center transition ${
                    isDragging
                      ? "drop-glow border-[#00D4FF] bg-cyan-500/12"
                      : "border-slate-700/75 hover:border-cyan-500/45"
                  }`}
                >
                  <div className="relative mb-2.5 flex h-12 w-12 items-center justify-center rounded-2xl bg-gradient-to-br from-[#00D4FF]/20 to-[#2563EB]/30 text-[#00D4FF] ring-1 ring-cyan-400/25">
                    {isDragging && (
                      <span className="radar-ring absolute inset-0 rounded-2xl border border-[#00D4FF]" />
                    )}
                    <FileUp className="h-6 w-6" />
                  </div>
                  <h2 className="text-sm font-semibold text-white sm:text-base">
                    {isDragging
                      ? "Thả tệp hoặc thư mục để bắt đầu truyền mã hóa"
                      : selectedOnlinePeers.length === 1
                        ? `Kéo-thả tệp hoặc thư mục vào đây để gửi tới ${selectedOnlinePeers[0].device_name}`
                        : selectedOnlinePeers.length > 1
                          ? `Kéo-thả tệp hoặc thư mục vào đây để gửi đồng thời tới ${selectedOnlinePeers.length} máy`
                          : "Chọn thiết bị ở cột trái, sau đó kéo-thả tệp/thư mục vào đây"}
                  </h2>
                  <p className="mt-0.5 text-xs text-slate-400">
                    {adaptiveStreams} luồng TCP thích ứng • Hàng đợi ưu tiên (&lt; 8 MB trước) • Smart Bypass LZ4 • BLAKE3
                  </p>

                  <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
                    <button
                      onClick={() => pickAndSend(false)}
                      disabled={selectedOnlinePeers.length === 0}
                      className="inline-flex cursor-pointer items-center gap-2 rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-4 py-2 text-xs font-semibold text-slate-950 shadow-lg shadow-cyan-500/15 transition hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      <FileUp className="h-4 w-4" />
                      Chọn File
                    </button>
                    <button
                      onClick={() => pickAndSend(true)}
                      disabled={selectedOnlinePeers.length === 0}
                      className="inline-flex cursor-pointer items-center gap-2 rounded-xl border border-slate-700 bg-slate-800/80 px-4 py-2 text-xs font-medium text-slate-100 transition hover:border-cyan-400/50 hover:bg-slate-800 disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      <FolderUp className="h-4 w-4 text-cyan-300" />
                      Chọn Thư mục
                    </button>
                    <button
                      onClick={handleSendClipboard}
                      disabled={selectedOnlinePeers.length === 0}
                      className="inline-flex cursor-pointer items-center gap-2 rounded-xl border border-cyan-500/30 bg-cyan-500/10 px-4 py-2 text-xs font-medium text-cyan-200 transition hover:bg-cyan-500/20 disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      <Clipboard className="h-4 w-4" />
                      Gửi Clipboard ngay
                    </button>
                    <button
                      onClick={() => void handleStartRegionSnip()}
                      className="inline-flex cursor-pointer items-center gap-2 rounded-xl border border-violet-500/35 bg-violet-500/12 px-4 py-2 text-xs font-medium text-violet-200 transition hover:bg-violet-500/22"
                      title="Chụp & cắt vùng màn hình (Ctrl+Shift+S)"
                    >
                      <Scissors className="h-4 w-4" />
                      Chụp vùng màn hình
                    </button>
                  </div>
                </div>

                {/* Quick Note / Link Bar + Received Note Banner */}
                <div className="glass-panel rounded-xl p-3">
                  <form
                    onSubmit={(e) => {
                      e.preventDefault();
                      void handleSendQuickNote();
                    }}
                    className="flex items-center gap-2"
                  >
                    <MessageSquareText className="h-4 w-4 shrink-0 text-violet-300" />
                    <input
                      type="text"
                      value={quickNoteInput}
                      onChange={(e) => setQuickNoteInput(e.target.value)}
                      placeholder={
                        selectedOnlinePeers.length === 1
                          ? `Gửi nhanh ghi chú hoặc link tới ${selectedOnlinePeers[0].device_name}...`
                          : selectedOnlinePeers.length > 1
                            ? `Gửi nhanh ghi chú hoặc link tới ${selectedOnlinePeers.length} máy...`
                            : "Chọn thiết bị online để gửi nhanh ghi chú / link..."
                      }
                      disabled={selectedOnlinePeers.length === 0 || sendingNote}
                      className="min-w-0 flex-1 rounded-lg border border-slate-800 bg-[#060911] px-3 py-1.5 text-xs text-slate-100 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none disabled:opacity-50"
                    />
                    <button
                      type="submit"
                      disabled={selectedOnlinePeers.length === 0 || !quickNoteInput.trim() || sendingNote}
                      className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-lg bg-violet-500/20 px-3 py-1.5 text-xs font-semibold text-violet-200 transition hover:bg-violet-500/30 disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      <Send className="h-3.5 w-3.5" />
                      Gửi Note
                    </button>
                    <button
                      type="button"
                      disabled={selectedOnlinePeers.length === 0 && peers.filter((p) => p.online).length === 0}
                      onClick={() => {
                        const target =
                          selectedOnlinePeers[0] ?? peers.find((p) => p.online);
                        if (target) openPeerChat(target.device_id);
                      }}
                      className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-lg border border-violet-500/30 bg-violet-500/10 px-2.5 py-1.5 text-xs font-medium text-violet-200 transition hover:bg-violet-500/20 disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      <MessageSquareText className="h-3.5 w-3.5" />
                      Chat E2EE
                    </button>
                  </form>

                  {receivedNote && (
                    <div className="mt-2.5 flex items-start justify-between gap-3 rounded-lg border border-violet-500/30 bg-violet-500/10 px-3 py-2 text-xs">
                      <div className="min-w-0 flex-1">
                        <p className="text-[10px] font-semibold text-violet-300">
                          Ghi chú từ {receivedNote.peer_name}
                        </p>
                        <p className="mt-0.5 break-all text-slate-100">{receivedNote.text}</p>
                      </div>
                      <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                        <button
                          type="button"
                          onClick={handleCopyReceivedNote}
                          className="inline-flex cursor-pointer items-center gap-1 rounded-md bg-slate-800 px-2 py-1 text-[11px] font-medium text-slate-200 hover:bg-cyan-500/20 hover:text-cyan-200"
                        >
                          {copiedNote ? (
                            <Check className="h-3 w-3 text-emerald-400" />
                          ) : (
                            <Copy className="h-3 w-3" />
                          )}
                          {copiedNote ? "Đã copy" : "Copy"}
                        </button>
                        {receivedNoteContext?.url && (
                          <button
                            type="button"
                            onClick={() => handleOpenExternalUrl(receivedNoteContext.url!)}
                            className="inline-flex cursor-pointer items-center gap-1 rounded-md bg-cyan-500/20 px-2 py-1 text-[11px] font-semibold text-cyan-200 hover:bg-cyan-500/30"
                          >
                            <ExternalLink className="h-3 w-3" />
                            Mở trình duyệt
                          </button>
                        )}
                        {receivedNoteContext?.otpOrToken && (
                          <button
                            type="button"
                            onClick={() => {
                              void navigator.clipboard
                                .writeText(receivedNoteContext.otpOrToken!)
                                .then(() =>
                                  showToast(
                                    `Đã copy mã ${receivedNoteContext.otpOrToken} vào Clipboard`,
                                  ),
                                )
                                .catch(() => {});
                            }}
                            className="inline-flex cursor-pointer items-center gap-1 rounded-md bg-emerald-500/20 px-2 py-1 text-[11px] font-semibold text-emerald-200 hover:bg-emerald-500/30"
                          >
                            <KeyRound className="h-3 w-3" />
                            Copy mã {receivedNoteContext.otpOrToken}
                          </button>
                        )}
                        {receivedNoteContext?.shortCommand && (
                          <button
                            type="button"
                            onClick={() => {
                              void navigator.clipboard
                                .writeText(receivedNoteContext.shortCommand!)
                                .then(() =>
                                  showToast("Đã copy lệnh vào Clipboard — sẵn sàng dán Terminal"),
                                )
                                .catch(() => {});
                            }}
                            className="inline-flex cursor-pointer items-center gap-1 rounded-md bg-amber-500/20 px-2 py-1 text-[11px] font-semibold text-amber-200 hover:bg-amber-500/30"
                          >
                            <Terminal className="h-3 w-3" />
                            Copy &amp; dùng ngay
                          </button>
                        )}
                        {receivedNoteContext?.isCodeOrLong && selectedOnlinePeers[0] && (
                          <button
                            type="button"
                            onClick={() =>
                              void handleSendTextAsFile(
                                selectedOnlinePeers[0].device_id,
                                receivedNoteContext.suggestedFilename,
                                receivedNote.text,
                              )
                            }
                            className="inline-flex cursor-pointer items-center gap-1 rounded-md bg-cyan-500/18 px-2 py-1 text-[11px] font-semibold text-cyan-200 hover:bg-cyan-500/28"
                          >
                            <FileCode2 className="h-3 w-3" />
                            Gửi thành {receivedNoteContext.suggestedFilename}
                          </button>
                        )}
                        <button
                          type="button"
                          onClick={() => setReceivedNote(null)}
                          className="cursor-pointer rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-white"
                        >
                          <X className="h-3 w-3" />
                        </button>
                      </div>
                    </div>
                  )}
                </div>

                {/* Active Transfers with Live Speed Sparklines */}
                <div className="flex min-h-0 flex-1 flex-col">
                  <div className="mb-2 flex items-center justify-between px-1">
                    <h3 className="text-xs font-semibold tracking-wider text-slate-400 uppercase">
                      Tiến trình truyền ({activeTransfers.length})
                    </h3>
                    {activeTransfers.length > 0 && (
                      <button
                        onClick={() =>
                          setTransfers((prev) => {
                            const next: Record<string, TransferProgressEvent> = {};
                            for (const [k, v] of Object.entries(prev)) {
                              if (
                                v.status === "in_progress" ||
                                v.status === "pending" ||
                                v.status === "paused"
                              ) {
                                next[k] = v;
                              }
                            }
                            return next;
                          })
                        }
                        className="cursor-pointer text-[11px] text-slate-400 hover:text-cyan-300"
                      >
                        Xóa mục đã xong
                      </button>
                    )}
                  </div>

                  <div className="flex-1 space-y-2.5 overflow-y-auto pr-1">
                    {activeTransfers.length === 0 ? (
                      <div className="glass-panel flex h-24 items-center justify-center rounded-xl text-xs text-slate-500">
                        Chưa có phiên truyền nào đang chạy
                      </div>
                    ) : (
                      activeTransfers.map((tr) => (
                        <div key={tr.transfer_id} className="glass-panel rounded-xl p-3.5">
                          <div className="flex items-center justify-between gap-2">
                            <div className="flex min-w-0 items-center gap-2">
                              {tr.direction === "send" ? (
                                <ArrowUpRight className="h-4 w-4 shrink-0 text-blue-400" />
                              ) : (
                                <ArrowDownLeft className="h-4 w-4 shrink-0 text-[#00D4FF]" />
                              )}
                              <span className="truncate text-sm font-medium text-white">
                                {tr.file_name}
                              </span>
                              <span className="shrink-0 text-xs text-slate-400 tabular-nums">
                                ({formatBytes(tr.total_bytes)})
                              </span>
                            </div>

                            <div className="flex shrink-0 items-center gap-1.5">
                              <StatusPill status={tr.status} />
                              {tr.status === "in_progress" && (
                                <button
                                  onClick={() => handlePauseTransfer(tr.transfer_id)}
                                  className="cursor-pointer rounded-lg p-1 text-slate-400 hover:bg-amber-500/20 hover:text-amber-300"
                                  title="Tạm dừng"
                                >
                                  <Pause className="h-3.5 w-3.5" />
                                </button>
                              )}
                              {tr.status === "paused" && (
                                <button
                                  onClick={() => handleResumeTransfer(tr.transfer_id)}
                                  className="cursor-pointer rounded-lg p-1 text-amber-300 hover:bg-emerald-500/20 hover:text-emerald-300"
                                  title="Tiếp tục"
                                >
                                  <Play className="h-3.5 w-3.5" />
                                </button>
                              )}
                              {(tr.status === "in_progress" ||
                                tr.status === "pending" ||
                                tr.status === "paused") && (
                                <button
                                  onClick={() => handleCancelTransfer(tr.transfer_id)}
                                  className="cursor-pointer rounded-lg p-1 text-slate-400 hover:bg-rose-500/20 hover:text-rose-300"
                                  title="Hủy truyền"
                                >
                                  <X className="h-3.5 w-3.5" />
                                </button>
                              )}
                            </div>
                          </div>

                          <div className="mt-2.5 h-2 w-full overflow-hidden rounded-full bg-slate-800/90">
                            <div
                              className={`h-full rounded-full transition-all duration-150 ${
                                tr.status === "failed" || tr.status === "cancelled"
                                  ? "bg-rose-500"
                                  : tr.status === "paused"
                                    ? "bg-amber-400"
                                    : "bg-gradient-to-r from-[#00D4FF] to-[#2563EB]"
                              }`}
                              style={{ width: `${Math.max(0, Math.min(100, tr.percent))}%` }}
                            />
                          </div>

                          <div className="mt-2 flex flex-wrap items-center justify-between gap-2 text-[11px] text-slate-400">
                            <span className="tabular-nums">
                              {tr.direction === "send" ? "Tới" : "Từ"} {tr.peer_name} •{" "}
                              {tr.percent.toFixed(1)}% •{" "}
                              <strong className="font-mono text-cyan-300">
                                {tr.speed_mbps.toFixed(1)} MB/s
                              </strong>{" "}
                              • ETA {formatEta(tr.eta_secs)}
                            </span>
                            {(speedSeries[tr.transfer_id]?.length ?? 0) >= 2 && (
                              <SpeedSparkline
                                id={tr.transfer_id}
                                samples={speedSeries[tr.transfer_id] ?? []}
                              />
                            )}
                          </div>
                          {tr.error && (
                            <p className="mt-1 text-[11px] text-rose-400">{tr.error}</p>
                          )}
                        </div>
                      ))
                    )}
                  </div>
                </div>
              </div>
            )}

            {activeTab === "clipboard" && (
              <ClipboardView
                items={clipboardHistory}
                selectedPeers={selectedPeers}
                onRestore={handleRestoreClipboardItem}
                onResend={handleResendClipboardItem}
                onClear={handleClearClipboardHistory}
              />
            )}

            {activeTab === "history" && (
              <HistoryView
                items={history}
                incompleteTransfers={incompleteTransfers}
                selectedOnlinePeers={selectedOnlinePeers}
                onOpenFolder={handleOpenFolder}
                onOpenFile={handleOpenFile}
                onOpenUrl={handleOpenExternalUrl}
                onResendItem={handleResendHistoryItem}
                onClearHistory={handleClearHistory}
                onDiscardIncomplete={handleDiscardIncomplete}
              />
            )}

            {activeTab === "settings" && settings && (
              <SettingsView
                settings={settings}
                appVersion={appVersion}
                networkFingerprint={license?.network_fingerprint ?? "—"}
                firewallReady={firewallReady}
                firewallBusy={firewallBusy}
                peers={peers}
                selectedPeers={selectedPeers}
                trustedPeers={trustedPeers}
                syncActivityLogs={syncActivityLogs}
                pushingUpdate={pushingUpdate}
                githubUpdate={githubUpdate}
                checkingGithubUpdate={checkingGithubUpdate}
                downloadingGithubUpdate={downloadingGithubUpdate}
                applyingUpdate={applyingUpdate}
                githubDownloadProgress={githubDownloadProgress}
                onCheckGithubUpdate={handleCheckGithubUpdate}
                onDownloadGithubUpdate={handleDownloadGithubUpdate}
                onPushSelfUpdate={handlePushSelfUpdate}
                onEnsureFirewall={handleEnsureFirewall}
                onUpdateSettings={handleUpdateSettings}
                onRemoveTrustedPeer={handleRemoveTrustedPeer}
                onUpdateTrustedPeerRules={handleUpdateTrustedPeerRules}
                onTriggerFolderSync={handleTriggerFolderSync}
                onRefreshSyncLogs={handleRefreshSyncLogs}
                onRunLanBenchmark={handleRunLanBenchmark}
                onApplyConfigProfile={handleApplyConfigProfile}
                onExportDiagnosticBundle={handleExportDiagnosticBundle}
                onOpenDownloadFolder={handleOpenFolder}
                onOpenExternalUrl={handleOpenExternalUrl}
              />
            )}
          </div>
        </main>
      </div>

      {/* First-Run Setup Wizard */}
      {settings && !settings.onboarding_completed && (
        <OnboardingWizard
          settings={settings}
          appVersion={appVersion}
          onComplete={handleUpdateSettings}
        />
      )}

      {/* Modals */}
      {pinDisplay && (
        <PairingPinDisplayModal
          peerName={pinDisplay.peer_name}
          pin={pinDisplay.pin}
          onClose={() => setPinDisplay(null)}
        />
      )}
      {pinInput && (
        <PairingPinInputModal
          peerName={pinInput.peer_name}
          onConfirm={handleConfirmPairing}
          onCancel={() => setPinInput(null)}
          error={pinError}
          busy={pinBusy}
        />
      )}
      {incomingOffer && (
        <IncomingOfferModal offer={incomingOffer} onRespond={handleRespondOffer} />
      )}
      {showWebDrop && (
        <WebDropModal onClose={() => setShowWebDrop(false)} onNotify={showToast} />
      )}
      {pendingUpdate && (
        <AppUpdateModal
          update={pendingUpdate}
          busy={applyingUpdate}
          onConfirm={handleApplyUpdate}
          onDismiss={() => setPendingUpdate(null)}
        />
      )}

      <CommandPalette
        open={showCommandPalette}
        peers={peers}
        focusMode={settings?.focus_mode ?? false}
        onClose={() => setShowCommandPalette(false)}
        onSelectPeer={(peerId) => {
          setSelectedPeerIds([peerId]);
          setActiveTab("transfer");
        }}
        onOpenChat={(peerId) => openPeerChat(peerId)}
        onPickFiles={() => void pickAndSend(false)}
        onPickFolder={() => void pickAndSend(true)}
        onSendClipboard={() => void handleSendClipboard()}
        onStartSnip={() => void handleStartRegionSnip()}
        onOpenWebDrop={() => setShowWebDrop(true)}
        onTriggerSyncAll={() => void handleTriggerFolderSync()}
        onRunBenchmark={() => {
          const target = selectedOnlinePeers[0] ?? peers.find((p) => p.online);
          setActiveTab("settings");
          if (target) {
            void handleRunLanBenchmark(target.device_id, 128)
              .then((r) =>
                showToast(
                  `Benchmark (${r.peer_name}): ${r.throughput_mb_s.toFixed(1)} MB/s • RTT ${r.latency_ms.toFixed(1)} ms`,
                ),
              )
              .catch((err) => showToast(`Lỗi đo LAN: ${String(err)}`, "error"));
          } else {
            showToast("Chưa có thiết bị online để đo LAN", "error");
          }
        }}
        onToggleFocusMode={() => void handleToggleFocusMode()}
        onRescanPeers={() => void handleRescanPeers()}
        onSwitchTab={(tab) => setActiveTab(tab)}
      />

      <PeerChatDrawer
        open={chatOpen}
        peer={
          peers.find((p) => p.device_id === chatPeerId) ??
          selectedOnlinePeers[0] ??
          peers.find((p) => p.online) ??
          null
        }
        onlinePeers={peers.filter((p) => p.online)}
        messages={
          chatByPeer[
            chatPeerId ?? selectedOnlinePeers[0]?.device_id ?? peers.find((p) => p.online)?.device_id ?? ""
          ] ?? []
        }
        sending={sendingNote}
        onClose={() => setChatOpen(false)}
        onSelectPeer={(peerId) => openPeerChat(peerId)}
        onSendMessage={handleSendPeerChat}
        onSendTextAsFile={handleSendTextAsFile}
        onClearPeerChat={(peerId) =>
          setChatByPeer((prev) => ({ ...prev, [peerId]: [] }))
        }
        onOpenExternalUrl={(url) => void handleOpenExternalUrl(url)}
        onNotify={showToast}
      />

      {/* Toast */}
      {toast && (
        <div
          className={`fixed right-5 bottom-5 z-50 max-w-sm rounded-xl border px-4 py-3 text-xs font-medium shadow-xl backdrop-blur-md ${
            toast.kind === "error"
              ? "border-rose-500/40 bg-rose-950/90 text-rose-100"
              : "border-cyan-500/40 bg-slate-900/95 text-cyan-100"
          }`}
        >
          {toast.text}
        </div>
      )}
    </div>
  );
}

function TabButton({
  active,
  icon,
  label,
  onClick,
}: {
  active: boolean;
  icon: React.ReactNode;
  label: string;
  onClick: () => void;
}) {
  return (
    <button
      onClick={onClick}
      className={`inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition ${
        active
          ? "bg-gradient-to-r from-[#00D4FF]/20 to-[#2563EB]/25 text-cyan-200 ring-1 ring-cyan-400/30"
          : "text-slate-400 hover:text-slate-200"
      }`}
    >
      {icon}
      {label}
    </button>
  );
}

function StatusPill({ status }: { status: TransferProgressEvent["status"] }) {
  const styles: Record<TransferProgressEvent["status"], string> = {
    pending: "bg-amber-500/15 text-amber-300",
    in_progress: "bg-cyan-500/15 text-cyan-300",
    paused: "bg-amber-500/20 text-amber-200",
    completed: "bg-emerald-500/15 text-emerald-300",
    failed: "bg-rose-500/15 text-rose-300",
    cancelled: "bg-slate-700 text-slate-300",
    rejected: "bg-rose-500/15 text-rose-300",
  };
  const labels: Record<TransferProgressEvent["status"], string> = {
    pending: "Đang chờ",
    in_progress: "Đang truyền",
    paused: "Tạm dừng",
    completed: "Hoàn tất",
    failed: "Thất bại",
    cancelled: "Đã hủy",
    rejected: "Bị từ chối",
  };
  return (
    <span className={`rounded-full px-2 py-0.5 text-[10px] font-medium ${styles[status]}`}>
      {labels[status]}
    </span>
  );
}
