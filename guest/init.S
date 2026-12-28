/* Only PID 1 reports the running guest's kernel release on its console. */
.intel_syntax noprefix
.global _start
.section .text
_start:
    mov eax, 39                 /* getpid */
    syscall
    cmp eax, 1
    jne failed
    sub rsp, 400                /* struct new_utsname: six 65-byte fields */
    mov rdi, rsp
    mov eax, 63                 /* uname */
    syscall
    test rax, rax
    jne failed
    lea rsi, [rip + prefix]
    mov edx, ready - prefix
    call write_all
    lea rsi, [rsp + 130]        /* utsname.release */
    xor edx, edx
count:
    cmp byte ptr [rsi + rdx], 0
    je release
    inc edx
    cmp edx, 65
    jb count
    jmp failed
release:
    call write_all
    lea rsi, [rip + ready]
    mov edx, ready_end - ready
    call write_all
idle:
    mov eax, 34                 /* pause; the host releases the VM on success */
    syscall
    jmp idle
write_all:
    mov edi, 1
    mov eax, 1                  /* write to /dev/console */
    syscall
    test rax, rax
    jle failed
    add rsi, rax
    sub rdx, rax
    jnz write_all
    ret
failed:
    mov eax, 60
    mov edi, 1
    syscall
.section .rodata
prefix: .ascii "\nFEATHERDROID_RELEASE "
ready: .ascii "\nFEATHERDROID_READY pid=1\n"
ready_end:
.section .note.GNU-stack,"",@progbits
