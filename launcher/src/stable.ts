import { tx } from './render'

// The release players can fall back to, chosen for its performance in the game.
// Move it only after a newer one has proven itself the same way.
export function stableVersion(): string { return '1.0.8' }

export function olderThan(version: string, other: string): boolean {
  const [a, b] = [version, other].map(v => v.split('.').map(Number))
  const at = a.findIndex((n, i) => n !== b[i])
  return at >= 0 && a[at] < b[at]
}

export function stableBadge(version: string | undefined): string {
  return version === stableVersion() ? ` <span class="stable-badge">${tx('STABLE')}</span>` : ''
}
