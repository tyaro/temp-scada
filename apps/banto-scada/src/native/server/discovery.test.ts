import { describe, expect, it } from "vitest";
import {
  candidateMarks,
  candidateTitle,
  createDiscoveryHost,
  discoveryStateText,
  unsupportedText,
  type DiscoveryCandidate,
  type DiscoverySnapshot,
} from "./discovery";
import { createServerSettingsHost } from "./server-status";

const ID = "0190a0b0-0000-7000-8000-000000000001";

const candidate = (
  over: Partial<DiscoveryCandidate> = {},
): DiscoveryCandidate => ({
  instance: "scada-server-00000001._scada-server._tcp.local.",
  name: "SRV-A",
  serviceId: ID,
  version: "0.37.0",
  proto: "1",
  supported: true,
  port: 8740,
  addresses: ["192.0.2.7"],
  url: "https://192.0.2.7:8740",
  duplicate: false,
  ...over,
});

const browsing = (candidates: DiscoveryCandidate[]): DiscoverySnapshot => ({
  session: 7,
  state: "browsing",
  interfaces: 1,
  candidates,
});

describe("discovery (段階 2 D2)", () => {
  it("calls the three Editor commands, also through the settings host", async () => {
    const calls: string[] = [];
    const args: unknown[] = [];
    const invoke = async <T>(
      command: string,
      arg?: Record<string, unknown>,
    ): Promise<T> => {
      calls.push(command);
      args.push(arg);
      return browsing([]) as T;
    };
    const host = createDiscoveryHost(invoke);
    const started = await host.start();
    // 一覧・停止は、開始の答えの番号を渡す。
    await host.list(started.session);
    await host.stop(started.session);
    await createServerSettingsHost(invoke).discovery!.list(8);
    expect(args).toEqual([
      undefined,
      { session: 7 },
      { session: 7 },
      { session: 8 },
    ]);
    expect(calls).toEqual([
      "server_discover_start",
      "server_discover_list",
      "server_discover_stop",
      "server_discover_list",
    ]);
  });

  it("says what to do when nothing is found or it does not browse", () => {
    expect(discoveryStateText(browsing([]), null)).toBe(
      "見つかりません。同じ網か、防火壁を確かめるか、URL を手で入れてください。",
    );
    expect(discoveryStateText(browsing([candidate()]), null)).toBeNull();
    expect(
      discoveryStateText(
        { session: 1, state: "public_only", candidates: [] },
        null,
      ),
    ).toBe("パブリックの網では探しません。URL を手で入れてください。");
    expect(
      discoveryStateText(
        { session: 1, state: "unknown_network", candidates: [] },
        null,
      ),
    ).toContain("網の種類が分からない");
    expect(
      discoveryStateText(
        { session: 1, state: "failed", message: "5353", candidates: [] },
        null,
      ),
    ).toBe("探せません（5353）。URL を手で入れてください。");
    expect(discoveryStateText(null, "IPC")).toContain("URL を手で入れて");
  });

  it("marks the saved server as registered and tells a changed URL without changing it", () => {
    const saved = {
      mode: "shared" as const,
      url: "https://198.51.100.9:8740",
      serviceId: ID.toUpperCase(),
      certificateFingerprint: "AB".repeat(32),
    };
    expect(candidateMarks(candidate(), saved)).toEqual({
      registered: true,
      savedUrl: "https://198.51.100.9:8740",
    });
    expect(
      candidateMarks(candidate({ url: "https://198.51.100.9:8740/" }), saved),
    ).toEqual({ registered: true, savedUrl: null });
    expect(
      candidateMarks(candidate({ serviceId: "other" }), saved).registered,
    ).toBe(false);
    expect(candidateMarks(candidate(), { mode: "local" })).toEqual({
      registered: false,
      savedUrl: null,
    });
    expect(candidateMarks(candidate(), undefined).registered).toBe(false);
  });

  it("titles a candidate by its name or instance and names an unsupported one", () => {
    expect(candidateTitle(candidate())).toBe("SRV-A");
    expect(candidateTitle(candidate({ name: null }))).toBe(
      "scada-server-00000001",
    );
    expect(unsupportedText(candidate())).toBeNull();
    expect(unsupportedText(candidate({ supported: false, proto: "2" }))).toBe(
      "対応していない版（proto 2）",
    );
    expect(
      unsupportedText(candidate({ supported: false, serviceId: null })),
    ).toContain("serviceId がありません");
  });
});
