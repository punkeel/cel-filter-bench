#!/usr/bin/env python3
"""Generate benchmark comparison charts for CEL cel::fast vs wirefilter."""
import matplotlib
matplotlib.use('Agg')
import matplotlib.pyplot as plt
import numpy as np
import sys

dark = '--dark' in sys.argv
suffix = '-dark' if dark else ''

# Color palette
if dark:
    plt.style.use('dark_background')
    bg = '#1a1a2e'
    text = '#e0e0e0'
    grid = '#333355'
    colors_wf = '#4ecdc4'
    colors_ast = '#ff6b6b'
    colors_fast = '#7bed9f'
    colors_schema = '#ffa502'
else:
    bg = '#ffffff'
    text = '#333333'
    grid = '#e0e0e0'
    colors_wf = '#2a9d8f'
    colors_ast = '#e76f51'
    colors_fast = '#264653'
    colors_schema = '#f4a261'

plt.rcParams['figure.facecolor'] = bg
plt.rcParams['axes.facecolor'] = bg
plt.rcParams['text.color'] = text
plt.rcParams['axes.labelcolor'] = text
plt.rcParams['xtick.color'] = text
plt.rcParams['ytick.color'] = text
plt.rcParams['axes.edgecolor'] = grid
plt.rcParams['grid.color'] = grid
plt.rcParams['axes.grid'] = True
plt.rcParams['grid.alpha'] = 0.5

def save(fig, name):
    fig.savefig(f'{name}{suffix}.png', dpi=150, bbox_inches='tight',
                facecolor=bg, edgecolor='none')
    print(f'Saved {name}{suffix}.png')

# ==================== Chart 1: Four approaches comparison ====================
fig, ax = plt.subplots(figsize=(10, 5))

expressions = ['port == 80', 'method == "GET"', 'port range', 'port IN set', 'multi-field']
wirefilter = [3.0, 6.7, 8.0, 6.4, 16.0]
cel_ast = [45.6, 53.0, 128.1, 52.7, 142.4]
cel_fast = [1.7, 6.0, 4.7, 2.8, 14.0]

x = np.arange(len(expressions))
width = 0.22

bars1 = ax.bar(x - width, wirefilter, width, label='wirefilter', color=colors_wf)
bars2 = ax.bar(x, cel_ast, width, label='CEL AST', color=colors_ast)
bars3 = ax.bar(x + width, cel_fast, width, label='cel::fast (schema)', color=colors_fast)

ax.set_ylabel('Execution time (ns, lower is better)')
ax.set_title('CEL cel::fast vs wirefilter — all approaches (log scale)')
ax.set_xticks(x)
ax.set_xticklabels(expressions, rotation=12, ha='right')
ax.legend(loc='upper left', ncol=2)
ax.set_yscale('log')
ax.set_ylim(1, 500)

for bars in [bars1, bars2, bars3]:
    for bar in bars:
        height = bar.get_height()
        ax.annotate(f'{height:.1f}',
                    xy=(bar.get_x() + bar.get_width() / 2, height),
                    xytext=(0, 3), textcoords="offset points",
                    ha='center', va='bottom', fontsize=8, color=text)

save(fig, 'chart-four-approaches')
plt.close()

# ==================== Chart 2: Speedup vs wirefilter ====================
fig, ax = plt.subplots(figsize=(10, 5))

labels = ['port == 80', 'method == "GET"', 'port range', 'port IN set', 'multi-field']
ast_slower = [45.6/3.0, 53.0/6.7, 128.1/8.0, 52.7/6.4, 142.4/16.0]
fast_faster = [3.0/1.7, 6.7/6.0, 8.0/4.7, 6.4/2.8, 16.0/14.0]

x = np.arange(len(labels))
width = 0.3

bars1 = ax.bar(x - width/2, ast_slower, width, label='CEL AST (slower = higher bar)', color=colors_ast)
bars2 = ax.bar(x + width/2, fast_faster, width, label='cel::fast (faster = higher bar)', color=colors_fast)

ax.set_ylabel('Factor vs wirefilter')
ax.set_title('Speedup relative to wirefilter')
ax.set_xticks(x)
ax.set_xticklabels(labels, rotation=12, ha='right')
ax.legend(loc='upper right')
ax.axhline(y=1, color=grid, linestyle='--', linewidth=1, alpha=0.7)
ax.set_ylim(0, 25)

for bars in [bars1, bars2]:
    for bar in bars:
        height = bar.get_height()
        ax.annotate(f'{height:.1f}×',
                    xy=(bar.get_x() + bar.get_width() / 2, height),
                    xytext=(0, 3), textcoords="offset points",
                    ha='center', va='bottom', fontsize=8, color=text)

save(fig, 'chart-speedup-vs-wirefilter')
plt.close()

# ==================== Chart 3: Optimization layer breakdown ====================
fig, ax = plt.subplots(figsize=(8, 5))

layers = ['AST\ninterpreter', 'FilterNode\nenum dispatch', 'Typed\narrays', 'Closure\ndispatch', 'Noise\nfloor']
times = [45.6, 3.7, 3.0, 1.6, 0.4]
colors = [colors_ast, '#888888', '#66b3ff', colors_fast, '#aaaaaa']

bars = ax.bar(layers, times, color=colors, width=0.6)

ax.set_ylabel('Time (ns, log scale)')
ax.set_title('Optimization layer breakdown (port == 80)')
ax.set_yscale('log')
ax.set_ylim(0.2, 100)

for bar, t in zip(bars, times):
    ax.annotate(f'{t:.1f} ns',
                xy=(bar.get_x() + bar.get_width() / 2, bar.get_height()),
                xytext=(0, 5), textcoords="offset points",
                ha='center', va='bottom', fontsize=9, color=text)

save(fig, 'chart-layer-breakdown')
plt.close()

print('All charts generated.')
