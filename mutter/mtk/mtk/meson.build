mtk_mtk_includesubdir = mtk_includesubdir / 'mtk'

mtk_headers = [
  'mtk-anonymous-file.h',
  'mtk-dbus.h',
  'mtk-dispose-bin.h',
  'mtk-file-utils.h',
  'mtk-idle.h',
  'mtk-macros.h',
  'mtk-monitor-transform.h',
  'mtk-rectangle.h',
  'mtk-region.h',
  'mtk-time-utils.h',
  'mtk-utils.h',
  'mtk.h',
]

mtk_sources = [
  'mtk-anonymous-file.c',
  'mtk-dbus.c',
  'mtk-dispose-bin.c',
  'mtk-file-utils.c',
  'mtk-idle.c',
  'mtk-rectangle.c',
  'mtk-region.c',
  'mtk-time-utils.c',
  'mtk-utils.c',
]

if have_xwayland
  mtk_sources += 'mtk-x11-errors.c'
  mtk_headers += [
    'mtk-x11-errors.h',
    'mtk-x11.h',
  ]
endif

mtk_private_headers = []

# Guard the layouts and enum conversions at the C ABI.
abi_prefix = '#include <stddef.h>\n#define MTK_COMPILATION 1\n#include "mtk/mtk-rectangle.h"'
abi_checks = [
  'sizeof(int) == 4',
  'sizeof(MtkRectangle) == 16',
  '_Alignof(MtkRectangle) == 4',
  'offsetof(MtkRectangle, x) == 0',
  'offsetof(MtkRectangle, y) == 4',
  'offsetof(MtkRectangle, width) == 8',
  'offsetof(MtkRectangle, height) == 12',
  'sizeof(graphene_rect_t) == 16',
  '_Alignof(graphene_rect_t) == 4',
  'offsetof(graphene_rect_t, origin.x) == 0',
  'offsetof(graphene_rect_t, origin.y) == 4',
  'offsetof(graphene_rect_t, size.width) == 8',
  'offsetof(graphene_rect_t, size.height) == 12',
  'sizeof(MtkRoundingStrategy) == 4',
  'MTK_ROUNDING_STRATEGY_SHRINK == 0',
  'MTK_ROUNDING_STRATEGY_GROW == 1',
  'MTK_ROUNDING_STRATEGY_ROUND == 2',
  'sizeof(MtkMonitorTransform) == 4',
  'MTK_MONITOR_N_TRANSFORMS == 8',
  'MTK_MONITOR_TRANSFORM_NORMAL == 0',
  'MTK_MONITOR_TRANSFORM_90 == 1',
  'MTK_MONITOR_TRANSFORM_180 == 2',
  'MTK_MONITOR_TRANSFORM_270 == 3',
  'MTK_MONITOR_TRANSFORM_FLIPPED == 4',
  'MTK_MONITOR_TRANSFORM_FLIPPED_90 == 5',
  'MTK_MONITOR_TRANSFORM_FLIPPED_180 == 6',
  'MTK_MONITOR_TRANSFORM_FLIPPED_270 == 7',
  'sizeof(graphene_euler_order_t) == 4',
  'GRAPHENE_EULER_ORDER_SYXZ == 12',
  'sizeof(graphene_euler_t) <= 32',
  '_Alignof(graphene_euler_t) <= 16',
  'sizeof(graphene_point3d_t) == 12',
  '_Alignof(graphene_point3d_t) == 4',
  'offsetof(graphene_point3d_t, x) == 0',
  'offsetof(graphene_point3d_t, y) == 4',
  'offsetof(graphene_point3d_t, z) == 8',
]
if cc.compute_int(' && '.join(abi_checks), prefix: abi_prefix,
                  dependencies: [graphene_dep, gobject_dep], include_directories: mtk_includepath) != 1
  error('Unsupported Mtk geometry ABI')
endif

rustc = find_program('rustc', version: '>=1.85')
gr8_rust_args = ['--edition=2024', '--crate-type=lib', '--emit=obj',
                 '-Copt-level=2', '-Crelocation-model=pic', '-Cpanic=abort']
gr8_geometry = files('geometry.rs')
mtk_rust = custom_target('gr8-mtk',
  input: 'lib.rs',
  output: 'gr8-mtk.o',
  depend_files: gr8_geometry + files('rectangle.rs', 'transform.rs'),
  command: [rustc, '--crate-name=gr8_mtk', gr8_rust_args, '@INPUT@', '-o', '@OUTPUT@'],
)

libmutter_mtk_name = 'mutter-mtk-' + libmutter_api_version
libmutter_mtk = library(libmutter_mtk_name,
  objects: mtk_rust,
  sources: [
    mtk_sources,
    mtk_headers,
    mtk_private_headers,
  ],
  version: '0.0.0',
  soversion: 0,
  c_args: mtk_c_args,
  include_directories: mtk_includes,
  dependencies: [mtk_deps],
  gnu_symbol_visibility: 'hidden',
  install_rpath: pkglibdir,
  install_dir: pkglibdir,
  install: true,
)
libmutter_mtk_dep = declare_dependency(
  link_with: libmutter_mtk,
  dependencies: mtk_deps,
)

if have_introspection
  mtk_introspection_args = introspection_args + [
    '-DMTK_SYSCONFDIR="@0@"'.format(prefix / sysconfdir),
    '-DMTK_COMPILATION=1',
    '-DG_LOG_DOMAIN="Mtk"'
  ]

  libmutter_mtk_gir = gnome.generate_gir(libmutter_mtk,
    sources: [
      mtk_sources,
      mtk_headers,
    ],
    nsversion: libmutter_api_version,
    namespace: 'Mtk',
    header: 'mtk/mtk.h',
    export_packages: [libmutter_mtk_name],
    includes: [
      'GObject-2.0',
      'Graphene-1.0',
    ],
    extra_args: mtk_introspection_args,
    kwargs: introspection_common,
  )

endif

install_headers(mtk_headers,
  subdir: mtk_mtk_includesubdir)


pkg.generate(libmutter_mtk,
  name: 'Mutter Toolkit',
  filebase: libmutter_mtk_name,
  description: 'Mutter Toolkit Private Library',
  libraries: [m_dep],
  subdirs: pkgname / 'mtk',
  requires: [mtk_pkg_deps],
  version: meson.project_version(),
  variables: [
    'apiversion=' + libmutter_api_version,
  ],
  install_dir: pcdir,
)
