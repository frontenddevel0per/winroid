# gles.py gl.xml > src/gles/table.rs: имена и типы аргументов функций OpenGL ES (реестр Khronos, Apache-2.0)
import sys, xml.etree.ElementTree as E
r = E.parse(sys.argv[1]).getroot(); want = []
def add(node):
    for c in node.iter('command'):
        if c.get('name') not in want: want.append(c.get('name'))
for f in r.findall('feature'):
    if f.get('name') in ('GL_ES_VERSION_2_0', 'GL_ES_VERSION_3_0', 'GL_ES_VERSION_3_1'):
        for q in f.findall('require'): add(q)
EXT = 'GL_OES_vertex_array_object GL_OES_mapbuffer GL_EXT_map_buffer_range GL_EXT_discard_framebuffer GL_EXT_texture_storage GL_EXT_debug_marker GL_EXT_debug_label GL_EXT_disjoint_timer_query GL_EXT_draw_buffers GL_EXT_instanced_arrays GL_EXT_draw_instanced GL_ANGLE_instanced_arrays GL_ANGLE_framebuffer_blit GL_OES_get_program_binary GL_EXT_separate_shader_objects GL_OES_texture_3D GL_KHR_robustness GL_EXT_robustness GL_EXT_buffer_storage GL_EXT_copy_image GL_EXT_draw_buffers_indexed GL_KHR_blend_equation_advanced GL_EXT_color_buffer_float'.split()
for x in r.find('extensions'):
    if x.get('name') in EXT:
        for q in x.findall('require'): add(q)
D = {}
for c in r.find('commands'): D[c.find('proto/name').text] = c
I = 'GLenum GLboolean GLbitfield GLbyte GLshort GLint GLubyte GLushort GLuint GLsizei GLclampx GLfixed'.split(); P = 'GLsizeiptr GLintptr GLsizeiptrARB GLintptrARB GLint64 GLuint64 GLsync GLint64EXT GLuint64EXT'.split()
def kind(p):
    s = ''.join(p.itertext()); t = p.findtext('ptype')
    if '*' in s: return 'p'
    if t in ('GLfloat', 'GLclampf'): return 'f'
    if t in I: return 'i'
    if t in P: return 'p'
    raise SystemExit('тип? ' + s)
print('// Собрано tools/gles.py из реестра Khronos (gl.xml, Apache-2.0). Руками не править.\nuse super::Raw;\npub static ALL: &[(&str, &str, Raw)] = &[')
for n in want:
    c = D[n]; pr = c.find('proto'); s = ''.join(pr.itertext()); t = pr.findtext('ptype')
    if 'DEBUGPROC' in ''.join(c.itertext()): continue
    ret = 'p' if '*' in s or t in P else 'b' if t == 'GLboolean' else 'v' if t is None else 'i'
    print(f'    f!("{n}" {ret} {" ".join(kind(p) for p in c.findall("param"))}),'.replace(' )', ')'))
print('];')
