/* 32-bit flat addressing. Boot: EBX=width, ECX=height. HLT hands the
   completed BGRX frame to the host; resume: EAX=event, EBX/ECX=click. */
.intel_syntax noprefix
.code32
.global _start
.section .text
_start:
    cld
    mov [width], ebx
    mov [height], ecx
    shr ebx, 1
    shr ecx, 1
    mov [pos_x], ebx
    mov [pos_y], ecx
    jmp repaint
input:
    cmp eax, 5
    jne arrows
    mov [pos_x], ebx
    mov [pos_y], ecx
    jmp clamp
arrows:
    cmp eax, 1
    jne 1f
    sub dword ptr [pos_x], 12
1:  cmp eax, 2
    jne 2f
    add dword ptr [pos_x], 12
2:  cmp eax, 3
    jne 3f
    sub dword ptr [pos_y], 12
3:  cmp eax, 4
    jne clamp
    add dword ptr [pos_y], 12
clamp:
    mov esi, offset pos_x
    mov edi, offset width
    mov ecx, 2
bound:
    mov eax, [esi]
    mov ebx, [edi]
    sub ebx, 10
    mov edx, 9
    cmp eax, edx
    cmovl eax, edx
    cmp eax, ebx
    cmovg eax, ebx
    mov [esi], eax
    add esi, 4
    add edi, 4
    loop bound
repaint:
    mov edi, 0x100000
    xor ebp, ebp
row:
    xor esi, esi
pixel:
    /* Dithered sky, sun, and two folded ridges. */
    mov eax, ebp
    shr eax, 2
    imul eax, 0x020101
    add eax, 0x202044
    mov ebx, [width]
    shr ebx, 2
    sub ebx, esi
    imul ebx, ebx
    mov edx, [height]
    shr edx, 1
    sub edx, 28
    sub edx, ebp
    imul edx, edx
    add ebx, edx
    cmp ebx, 1764
    ja mountains
    mov eax, 0xffb876
mountains:
    mov ecx, [height]
    shr ecx, 1
    sub ecx, ebp
    mov ebx, esi
    and ebx, 255
    sub ebx, 128
    mov edx, ebx
    neg edx
    cmovs edx, ebx
    shr edx, 1
    sub edx, 38
    cmp ecx, edx
    jg near_ridge
    mov eax, 0x443863
near_ridge:
    lea ebx, [esi+80]
    and ebx, 511
    sub ebx, 256
    mov edx, ebx
    neg edx
    cmovs edx, ebx
    shr edx, 1
    sub edx, 115
    cmp ecx, edx
    jg paint
    mov eax, 0x17233c
paint:
    stosd
    inc esi
    cmp esi, [width]
    jb pixel
    inc ebp
    cmp ebp, [height]
    jb row
    /* Draw a high-contrast crosshair with a dark outline. */
    mov ebp, -9
marker_row:
    mov edi, [pos_y]
    add edi, ebp
    imul edi, [width]
    add edi, [pos_x]
    lea edi, [edi*4+0x100000-36]
    mov esi, -9
marker_pixel:
    mov eax, esi
    imul eax, eax
    mov edx, ebp
    imul edx, edx
    cmp eax, edx
    cmova eax, edx
    cmp eax, 4
    ja skip
    mov edx, 0x0b1020
    cmp eax, 1
    ja store
    mov edx, 0xfff5bb
store:
    mov [edi], edx
skip:
    add edi, 4
    inc esi
    cmp esi, 9
    jle marker_pixel
    inc ebp
    cmp ebp, 9
    jle marker_row
    hlt
    jmp input
.align 4
width: .long 0
height: .long 0
pos_x: .long 0
pos_y: .long 0
