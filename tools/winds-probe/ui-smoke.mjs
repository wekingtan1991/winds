#!/usr/bin/env node
// Window probe entry point skeleton. Capture, steps and frame timing land with the probe ticket.
const args = process.argv.slice(2);

if (args.includes('--help') || args.includes('-h')) {
  console.log('Usage: node tools/winds-probe/ui-smoke.mjs --steps <steps-file>');
  process.exit(0);
}

console.error(
  'winds-probe: not implemented yet (skeleton only; see tools/winds-probe/README.md).',
);
process.exit(1);
