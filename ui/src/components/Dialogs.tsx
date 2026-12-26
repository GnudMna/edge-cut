// 更新・一括トリミングのエラー・終了確認のダイアログ

import { send } from "../bridge";
import { formatBytes } from "../lib/format";
import type { Snapshot } from "../types";
import { Button } from "./controls";
import { Dialog } from "./overlays";

export function Dialogs({ s }: { s: Snapshot }) {
  return (
    <>
      {s.update.open && <UpdateDialog s={s} />}
      {s.batch.errorsOpen && s.batch.errors.length + s.batch.aspectSkipped.length + s.batch.extraFramesDropped.length > 0 && (
        <BatchReportDialog errors={s.batch.errors} aspectSkipped={s.batch.aspectSkipped} extraFramesDropped={s.batch.extraFramesDropped} />
      )}
      {s.closeConfirm && <CloseConfirmDialog />}
    </>
  );
}

function UpdateDialog({ s }: { s: Snapshot }) {
  const phase = s.update.phase;
  const close = () => send({ type: "closeUpdate" });
  const closeButton = (
    <Button onClick={close} key="close">
      閉じる
    </Button>
  );

  switch (phase.kind) {
    case "idle":
    case "checking":
      return (
        <Dialog focusKey={phase.kind} title="アップデート" icon="refresh" onClose={close} actions={closeButton}>
          <div className="dialog-progress">
            <span className="spinner spinner-sm" />
            更新を確認しています…
          </div>
        </Dialog>
      );
    case "upToDate":
      return (
        <Dialog
          focusKey={phase.kind}
          title="最新版を使用しています"
          icon="check"
          tone="success"
          onClose={close}
          actions={
            <>
              <Button onClick={() => send({ type: "checkUpdate" })}>再確認</Button>
              <Button variant="primary" onClick={close}>
                閉じる
              </Button>
            </>
          }
        >
          <p>現在のバージョン: v{phase.current}</p>
        </Dialog>
      );
    case "available":
      return (
        <Dialog
          // 更新を始められるようになったら、主ボタンへフォーカスし直す
          focusKey={`${phase.kind}:${s.update.applyBlocked}`}
          title="新しいバージョンがあります"
          icon="download"
          onClose={close}
          actions={
            <>
              <Button onClick={close}>後で</Button>
              <Button variant="primary" icon="download" disabled={s.update.applyBlocked} onClick={() => send({ type: "applyUpdate" })}>
                更新する
              </Button>
            </>
          }
        >
          <dl className="kv">
            <dt>現在</dt>
            <dd>v{phase.current}</dd>
            <dt>最新</dt>
            <dd>
              <strong>v{phase.latest}</strong>
            </dd>
            <dt>サイズ</dt>
            <dd>{formatBytes(phase.size)}</dd>
          </dl>
          {s.update.applyBlocked ? (
            <p className="note note-warn">一括トリミングまたは保存の完了後に更新できる</p>
          ) : (
            <p className="muted small">更新プログラムがダウンロードと検証を行い、EdgeCut を終了して更新した後に起動し直す。ダウンロード中も EdgeCut は使える</p>
          )}
        </Dialog>
      );
    case "error":
      return (
        <Dialog
          focusKey={phase.kind}
          title="更新に失敗しました"
          icon="alert"
          tone="danger"
          onClose={close}
          actions={
            <>
              <Button onClick={close}>閉じる</Button>
              <Button variant="primary" onClick={() => send({ type: "checkUpdate" })}>
                再試行
              </Button>
            </>
          }
        >
          <p className="error-text">{phase.message}</p>
        </Dialog>
      );
    case "updaterRunning":
      return (
        <Dialog focusKey={phase.kind} title="アップデート" icon="download" onClose={close} actions={closeButton}>
          <p>更新プログラムで v{phase.latest} への更新を進めている</p>
          <p className="muted small">更新プログラムの画面を閉じると、更新せずに戻る</p>
        </Dialog>
      );
    case "exiting":
      return (
        <Dialog
          focusKey={phase.kind}
          title="アップデート"
          icon="refresh"
          actions={
            s.batch.running ? (
              <Button icon="stop" variant="danger" onClick={() => send({ type: "cancelBatch" })}>
                一括トリミングを中止
              </Button>
            ) : null
          }
        >
          <div className="dialog-progress">
            <span className="spinner spinner-sm" />
            更新のため EdgeCut を終了しています…
          </div>
          <p className="muted small">保存中の画像があれば、完了してから終了する</p>
        </Dialog>
      );
  }
}

type BatchReportProps = { errors: string[]; aspectSkipped: string[]; extraFramesDropped: string[] };

function BatchReportDialog({ errors, aspectSkipped, extraFramesDropped }: BatchReportProps) {
  const close = () => send({ type: "closeBatchErrors" });
  const failed = errors.length > 0;
  return (
    <Dialog
      title={failed ? "一括トリミングのエラー" : "一括トリミングの確認事項"}
      icon="alert"
      tone={failed ? "danger" : "warn"}
      wide
      onClose={close}
      actions={
        <>
          <Button icon="copy" onClick={() => void navigator.clipboard?.writeText([...errors, ...aspectSkipped, ...extraFramesDropped].join("\n"))}>
            すべてコピー
          </Button>
          <Button variant="primary" onClick={close}>
            閉じる
          </Button>
        </>
      }
    >
      {failed && <ReportList summary={`${errors.length} 件のファイルが失敗した`} entries={errors} />}
      {aspectSkipped.length > 0 && (
        <ReportList summary={`${aspectSkipped.length} 件のファイルはアスペクト比を固定せずに保存した`} entries={aspectSkipped} />
      )}
      {extraFramesDropped.length > 0 && (
        <ReportList summary={`${extraFramesDropped.length} 件のファイルは先頭の 1 フレーム (ページ) だけを保存した`} entries={extraFramesDropped} />
      )}
    </Dialog>
  );
}

function ReportList({ summary, entries }: { summary: string; entries: string[] }) {
  return (
    <>
      <p>{summary}</p>
      <ul className="error-list">
        {entries.map((e, i) => (
          <li key={i} className="mono">
            {e}
          </li>
        ))}
      </ul>
    </>
  );
}

function CloseConfirmDialog() {
  return (
    <Dialog
      title="一括トリミングを中止して終了しますか？"
      icon="alert"
      tone="danger"
      onClose={() => send({ type: "cancelClose" })}
      actions={
        <>
          <Button onClick={() => send({ type: "cancelClose" })}>続ける</Button>
          <Button variant="danger" onClick={() => send({ type: "confirmClose" })}>
            中止して終了
          </Button>
        </>
      }
    >
      <p className="muted">処理中のファイルは完了させ、未着手のファイルは処理しない</p>
    </Dialog>
  );
}
