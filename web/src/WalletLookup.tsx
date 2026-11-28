import { useState, type FormEvent } from 'react'
import { api, type Lookup } from './api'

// Minimal injected wallet support (Phantom, Backpack, Solflare all expose
// `window.solana` with `connect()`), used only to read the public key.
type InjectedWallet = { connect: () => Promise<{ publicKey: { toString(): string } }>; isPhantom?: boolean }
declare global {
  interface Window {
    solana?: InjectedWallet
  }
}

export function WalletLookup({ onSelect }: { onSelect: (id: number) => void }) {
  const [wallet, setWallet] = useState('')
  const [result, setResult] = useState<Lookup | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const run = async (address: string) => {
    setBusy(true)
    setError(null)
    setResult(null)
    try {
      const r = await api.lookup(address.trim())
      setResult(r)
      if (r.makers.length === 1) onSelect(r.makers[0].maker_id)
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (wallet.trim()) void run(wallet)
  }

  const connect = async () => {
    try {
      const { publicKey } = await window.solana!.connect()
      const address = publicKey.toString()
      setWallet(address)
      void run(address)
    } catch {
      setError('The wallet did not share an address.')
    }
  }

  return (
    <form className="lookup" onSubmit={submit}>
      <label htmlFor="wallet">Find a maker by wallet</label>
      <div className="lookup-row">
        <input
          id="wallet"
          value={wallet}
          onChange={(e) => setWallet(e.target.value)}
          placeholder="Solana address"
          spellCheck={false}
          autoComplete="off"
        />
        <button type="submit" disabled={busy || !wallet.trim()}>
          Find
        </button>
      </div>
      {typeof window !== 'undefined' && window.solana && (
        <button type="button" className="link" onClick={connect}>
          Use my connected wallet
        </button>
      )}
      {error && <p className="lookup-msg bad">{error}</p>}
      {result && result.makers.length === 0 && (
        <p className="lookup-msg">No Flint maker uses this wallet.</p>
      )}
      {result && result.makers.length > 0 && (
        <p className="lookup-msg">
          {result.makers.map((m) => (
            <span key={m.maker_id}>
              <button type="button" className="link" onClick={() => onSelect(m.maker_id)}>
                Maker {m.maker_id}
              </button>{' '}
              ({m.roles.join(', ')}){' '}
            </span>
          ))}
        </p>
      )}
    </form>
  )
}
